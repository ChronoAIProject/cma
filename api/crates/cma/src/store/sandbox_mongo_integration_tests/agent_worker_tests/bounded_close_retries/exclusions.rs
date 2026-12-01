use super::*;
use layer2_core::sandbox::store::plan_agent_cleanup_capacity_retry;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unchanged_failed_close_retry_then_step_change_uses_full_scan() {
    let f = Fixture::new(500).await;
    let failed = retry(&f.agent);
    assert_eq!(failed.agent.status, f.agent.status);
    let lease = failed.agent.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    assert_eq!(Some(lease), f.agent.operation_lease());
    assert_eq!(failed.agent.work.receipts, f.agent.work.receipts);
    let publication = repeated_retry(&f.store, failed.clone()).await;
    let before = f.complete_reads.load(Ordering::SeqCst);
    let bounded = scans::isolated_test(reads::isolated_test(async {
        f.store
            .commit_agent_work_repeated_failure(publication, None)
            .await
            .unwrap();
        assert_eq!(scans::snapshot(CALLER, true)[0], 0);
        reads::snapshot(AGENT_LOG)
    }))
    .await;
    assert_eq!(f.complete_reads.load(Ordering::SeqCst) - before, 0);
    assert_eq!(bounded[2], 1, "only the proof tail is consumed");
    assert_eq!(
        f.store.get_agent(&f.agent.id).await.unwrap(),
        Some(failed.agent)
    );

    let current = claim(&f.store, &f.agent.id, TWO_MINUTES).await;
    let mut changed = fixture::stop_publication(&current, TWO_MINUTES);
    changed
        .agent
        .work
        .receipts
        .push(fixture::close_receipt(&current, TWO_MINUTES));
    let before = f.complete_reads.load(Ordering::SeqCst);
    let full = scans::isolated_test(reads::isolated_test(async {
        f.store.commit_agent_work(changed.clone()).await.unwrap();
        assert_eq!(scans::snapshot(CALLER, true)[0], 1);
        reads::snapshot(AGENT_LOG)
    }))
    .await;
    assert_eq!(f.complete_reads.load(Ordering::SeqCst) - before, 1);
    assert!(full[2] >= current.conversation.last_seq);
    assert_eq!(
        f.store.get_agent(&f.agent.id).await.unwrap(),
        Some(changed.agent)
    );
    eprintln!(
        "close_retry unchanged scans=0 documents={} bytes={} changed scans=1 documents={} bytes={}",
        bounded[2], bounded[3], full[2], full[3]
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn close_retry_capacity_and_metadata_only_settlement_keep_full_audits() {
    let f = Fixture::new(10_000).await;
    f.change(doc! { "$unset": { INTEGRITY_FIELD: "" } }).await;
    scans::isolated_test(async {
        assert_eq!(
            f.store
                .append_agent_log(
                    &f.agent.id,
                    MINUTE.into(),
                    fixture::retained_failure("close_process", "runtime_unavailable"),
                )
                .await,
            Err(SandboxStoreError::AgentLogCapacityExceeded)
        );
        assert_eq!(scans::snapshot(ScanCaller::Other, true)[0], 1);
    })
    .await;
    for (at, ready_at) in [(MINUTE, TWO_MINUTES), (TWO_MINUTES, "2026-09-05T00:03:00Z")] {
        let current = if at == MINUTE {
            f.agent.clone()
        } else {
            claim(&f.store, &f.agent.id, at).await
        };
        let last = f
            .store
            .agent_log_entry(&current.id, current.conversation.last_seq)
            .await
            .unwrap();
        let mutation = plan_agent_cleanup_capacity_retry(
            &current,
            last.as_ref(),
            "worker",
            current.operation_lease().unwrap().op_fence,
            at,
            ready_at,
        )
        .unwrap();
        assert_eq!(mutation.agent_logs.len(), usize::from(at == MINUTE));
        scans::isolated_test(async {
            f.store.commit_agent_work(mutation).await.unwrap();
            assert_eq!(
                scans::snapshot(ScanCaller::CapacitySettlement(MajorOpKind::StopAgent), true)[0],
                1
            );
        })
        .await;
    }
    assert_eq!(
        f.store
            .agent_log
            .count_documents(doc! { "agent_id": f.agent.id.as_str() })
            .await
            .unwrap(),
        10_001
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn successful_close_keeps_full_validation_and_exact_effect_receipt() {
    let f = Fixture::new(500).await;
    let mut mutation = fixture::stop_publication(&f.agent, MINUTE);
    scans::isolated_test(async {
        assert_eq!(
            f.store.commit_agent_work(mutation.clone()).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(scans::snapshot(CALLER, true)[0], 1);
    })
    .await;
    mutation
        .agent
        .work
        .receipts
        .push(fixture::close_receipt(&f.agent, MINUTE));
    scans::isolated_test(async {
        f.store.commit_agent_work(mutation.clone()).await.unwrap();
        assert_eq!(scans::snapshot(CALLER, true)[0], 1);
    })
    .await;
    assert_eq!(
        f.store.get_agent(&f.agent.id).await.unwrap(),
        Some(mutation.agent)
    );
    f.cleanup().await;
}
