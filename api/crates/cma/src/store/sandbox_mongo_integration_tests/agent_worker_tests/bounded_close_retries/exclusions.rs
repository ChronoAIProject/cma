use super::*;
use layer2_core::sandbox::store::plan_agent_cleanup_capacity_retry;
use layer2_core::sandbox::AgentEffect;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unchanged_failed_close_retry_then_step_change_uses_full_scan() {
    let mut f = Fixture::new(500).await;
    let before_retry = f.row().await;
    let failed = retry(&f.agent);
    assert_eq!(failed.agent.status, f.agent.status);
    assert_eq!(failed.agent.work.step, AgentWorkStep::CloseProcess);
    let publication = repeated_retry(&f.store, failed.clone()).await;
    // A full retry audit enables the bounded proof on this same snapshot.
    f.store = f.store.with_bounded_close_retries(false);
    f.store
        .commit_agent_work_repeated_failure(publication.clone(), None)
        .await
        .unwrap();
    f.reset(before_retry).await;
    f.store = f.store.with_bounded_close_retries(true);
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
    let mut changed = retry(&current);
    changed.agent = current.clone();
    changed.appended_at = TWO_MINUTES.into();
    changed
        .agent
        .work
        .advance(
            "worker",
            changed.fence,
            AgentWorkStep::PublishStopped,
            TWO_MINUTES.into(),
        )
        .unwrap();
    changed.agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::CloseProcess,
        operation_id: format!("agent:{}:close:v1", current.id),
        request_sha256: "b".repeat(64),
        completed_at: TWO_MINUTES.into(),
    });
    changed.agent.revision += 1;
    changed.agent.updated_at = TWO_MINUTES.into();
    changed.agent_logs.clear();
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
            current.work.lease.as_ref().unwrap().fence,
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
    let mut mutation = retry(&f.agent);
    mutation.agent = f.agent.clone();
    mutation
        .agent
        .work
        .advance(
            "worker",
            mutation.fence,
            AgentWorkStep::PublishStopped,
            MINUTE.into(),
        )
        .unwrap();
    mutation.agent.revision += 1;
    mutation.agent.updated_at = MINUTE.into();
    mutation.agent_logs.clear();
    scans::isolated_test(async {
        assert_eq!(
            f.store.commit_agent_work(mutation.clone()).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(scans::snapshot(CALLER, true)[0], 1);
    })
    .await;
    mutation.agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::CloseProcess,
        operation_id: format!("agent:{}:close:v1", f.agent.id),
        request_sha256: "b".repeat(64),
        completed_at: MINUTE.into(),
    });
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
