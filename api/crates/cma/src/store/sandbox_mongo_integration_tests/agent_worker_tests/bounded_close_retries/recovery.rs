use super::*;
use layer2_core::sandbox::store::AgentRepeatedFailure;

async fn assert_recorded_retry(store: &MongoSandboxStore, publication: &AgentRepeatedFailure) {
    let expected = &publication.mutation.agent;
    assert_eq!(publication.marker.seq, expected.conversation.last_seq);
    assert_eq!(
        publication.marker.kind,
        fixture::retained_failure("close_process", "runtime_unavailable")
    );
    assert_eq!(
        store.get_agent(&expected.id).await.unwrap().as_ref(),
        Some(expected)
    );
    assert_eq!(
        store
            .agent_log_entry(&expected.id, expected.conversation.last_seq)
            .await
            .unwrap()
            .as_ref(),
        Some(&publication.marker)
    );
    assert_eq!(
        store
            .agent_log
            .count_documents(doc! {"agent_id": expected.id.as_str()})
            .await
            .unwrap(),
        expected.conversation.last_seq
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn close_retry_restart_mixed_writers_and_kill_switch_preserve_the_claim() {
    let mut f = Fixture::new(500).await;
    f.store = MongoSandboxStore::open(&f.client, &f.name)
        .await
        .unwrap()
        .with_fleet_log_percentage(100)
        .with_bounded_close_retries(true);
    // Independent stores have separate local writer locks, as separate API
    // processes do. Mongo revision/lease fences must decide the winning retry.
    let peer = MongoSandboxStore::open(&f.client, &f.name)
        .await
        .unwrap()
        .with_fleet_log_percentage(100)
        .with_bounded_close_retries(true);
    let initial = repeated_retry(&f.store, retry(&f.agent)).await;
    let before = f.row().await;
    // Reopening discards the process-local audit. Warm each replica through
    // a real publication while restoring the same input for the race.
    for store in [&f.store, &peer] {
        scans::isolated_test(async {
            store
                .commit_agent_work_repeated_failure(initial.clone(), None)
                .await
                .unwrap();
            assert_eq!(scans::snapshot(CALLER, true)[0], 1);
        })
        .await;
        f.reset(before.clone()).await;
    }
    scans::isolated_test(async {
        let (left, right) = tokio::join!(
            f.store
                .commit_agent_work_repeated_failure(initial.clone(), None),
            peer.commit_agent_work_repeated_failure(initial.clone(), None)
        );
        assert_eq!(
            [left.is_ok(), right.is_ok()].iter().filter(|v| **v).count(),
            1
        );
        assert_eq!(scans::snapshot(CALLER, true)[0], 0);
    })
    .await;
    assert_recorded_retry(&peer, &initial).await;
    let current = claim(&f.store, &f.agent.id, TWO_MINUTES).await;
    let mut mutation = retry(&current);
    mutation.appended_at = TWO_MINUTES.into();
    mutation.agent.updated_at = TWO_MINUTES.into();
    mutation.agent.work.ready_at = "2026-09-05T00:03:00Z".into();
    // Compatible full-path writers can interleave and maintain the same proof.
    let full_audit = repeated_retry(&f.store, mutation).await;
    let old = MongoSandboxStore::open(&f.client, &f.name)
        .await
        .unwrap()
        .with_bounded_close_retries(false);
    scans::isolated_test(async {
        old.commit_agent_work_repeated_failure(full_audit.clone(), None)
            .await
            .unwrap();
        assert_eq!(scans::snapshot(CALLER, true)[0], 1);
    })
    .await;
    assert_recorded_retry(&f.store, &full_audit).await;
    // The claim changes revision without changing history; the proof survives.
    let current = claim(&f.store, &f.agent.id, "2026-09-05T00:03:00Z").await;
    let mut mutation = retry(&current);
    mutation.appended_at = "2026-09-05T00:03:00Z".into();
    mutation.agent.updated_at = mutation.appended_at.clone();
    mutation.agent.work.ready_at = "2026-09-05T00:04:00Z".into();
    let bounded = repeated_retry(&f.store, mutation).await;
    scans::isolated_test(async {
        f.store
            .commit_agent_work_repeated_failure(bounded.clone(), None)
            .await
            .unwrap();
        assert_eq!(scans::snapshot(CALLER, true)[0], 0);
    })
    .await;
    assert_recorded_retry(&peer, &bounded).await;
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn close_retry_transient_commit_preserves_the_exact_retained_failure() {
    let f = Fixture::new(500).await;
    let publication = repeated_retry(&f.store, retry(&f.agent)).await;
    let admin = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
        .await
        .unwrap();
    admin.database("admin").run_command(doc! { "configureFailPoint": "failCommand", "mode": { "times": 1 },
        "data": { "failCommands": ["update"], "appName": &f.app, "errorCode": 112, "errorLabels": ["TransientTransactionError"] }
    }).await.unwrap();
    let result = f
        .store
        .commit_agent_work_repeated_failure(publication.clone(), None)
        .await;
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    result.unwrap();
    let reopened = MongoSandboxStore::open(&f.client, &f.name).await.unwrap();
    assert_recorded_retry(&reopened, &publication).await;
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn close_retry_unknown_commit_uses_complete_receipt_proof_without_reappend() {
    let f = Fixture::new(500).await;
    let publication = repeated_retry(&f.store, retry(&f.agent)).await;
    let admin = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
        .await
        .unwrap();
    admin.database("admin").run_command(doc! { "configureFailPoint": "failCommand", "mode": { "times": 5 },
        "data": { "failCommands": ["commitTransaction"], "appName": &f.app,
            "writeConcernError": { "code": 50, "codeName": "MaxTimeMSExpired", "errmsg": "injected ambiguous commit" } }
    }).await.unwrap();
    // Reconciliation runs in a spawned task that intentionally outlives caller
    // cancellation. Observe this client's commands across tasks, not task-local
    // scan counters, to prove the real unknown-commit path read all history.
    let before_reads = f.complete_reads.load(Ordering::SeqCst);
    let result = f
        .store
        .commit_agent_work_repeated_failure(publication.clone(), None)
        .await;
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    result.unwrap();
    assert_eq!(f.ambiguous_commits.load(Ordering::SeqCst), 5);
    assert_eq!(f.complete_reads.load(Ordering::SeqCst) - before_reads, 1);
    let reopened = MongoSandboxStore::open(&f.client, &f.name).await.unwrap();
    assert_recorded_retry(&reopened, &publication).await;
    let receipt = PublicationReceipt {
        segmented: None,
        retirement_woken: false,
        agent: publication.mutation.agent,
        worktree: None,
        event: None,
        sign_in_sandbox: None,
        logs: vec![],
    };
    assert!(reconcile_publication(&f.store, &receipt).await.unwrap());
    f.store
        .agent_log
        .delete_one(doc! { "agent_id": f.agent.id.as_str(), "seq": 250_i64 })
        .await
        .unwrap();
    assert_eq!(
        reconcile_publication(&f.store, &receipt).await,
        Err(SandboxStoreError::SequenceConflict)
    );
    assert!(f.row().await.contains_key(QUARANTINE_FIELD));
    f.cleanup().await;
}
