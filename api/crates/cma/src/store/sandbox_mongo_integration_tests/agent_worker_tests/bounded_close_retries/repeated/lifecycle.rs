use super::contracts::{proposal, seeded};
use super::*;
use layer2_core::sandbox::store::plan_agent_cleanup_capacity_retry;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn repeated_failure_mixed_writers_commit_one_exact_publication() {
    let f = seeded().await;
    let peer = MongoSandboxStore::open(&f.client, &f.name)
        .await
        .unwrap()
        .with_bounded_close_retries(false);
    let marker = f
        .store
        .agent_log_entry(&f.agent.id, f.agent.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    let repeated = proposal(&f.agent, &marker, TWO_MINUTES, "2026-09-05T00:03:00Z");
    let full_audit = proposal(&f.agent, &marker, TWO_MINUTES, "2026-09-05T00:04:00Z");
    let (new_result, old_result) = tokio::join!(
        f.store
            .commit_agent_work_repeated_failure(repeated.clone(), None),
        peer.commit_agent_work_repeated_failure(full_audit.clone(), None),
    );
    assert_ne!(new_result.is_ok(), old_result.is_ok());
    let expected = if new_result.is_ok() {
        assert_eq!(old_result, Err(SandboxStoreError::Conflict));
        repeated.mutation.agent
    } else {
        assert_eq!(new_result, Err(SandboxStoreError::Conflict));
        full_audit.mutation.agent
    };
    assert_eq!(
        f.store.get_agent(&f.agent.id).await.unwrap(),
        Some(expected.clone())
    );
    assert_eq!(
        f.store
            .agent_log
            .count_documents(doc! {"agent_id": f.agent.id.as_str()})
            .await
            .unwrap(),
        expected.conversation.last_seq
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn repeated_failure_policy_keeps_first_and_changed_class_full_audits() {
    let mut f = Fixture::new(500).await;
    f.store = f.store.with_retry_single_marker(true);
    for (at, due, class) in [
        (MINUTE, TWO_MINUTES, "first"),
        (TWO_MINUTES, "2026-09-05T00:03:00Z", "changed"),
    ] {
        if at != MINUTE {
            f.agent = f.claim(at).await;
        }
        let marker = f
            .store
            .append_agent_log(
                &f.agent.id,
                at.into(),
                fixture::retained_failure("close_process", class),
            )
            .await
            .unwrap();
        f.agent = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
        let publication = layer2_core::sandbox::store::plan_agent_repeated_failure(
            &f.agent,
            Some(&marker),
            class,
            "worker",
            f.agent.operation_lease().unwrap().op_fence,
            at,
            due,
        )
        .unwrap()
        .unwrap();
        scans::isolated_test(async {
            f.store
                .commit_agent_work_repeated_failure(publication, None)
                .await
                .unwrap();
            assert_eq!(scans::snapshot(CALLER, true)[0], 1);
        })
        .await;
    }
    assert_eq!(
        f.store
            .agent_log
            .count_documents(doc! {"agent_id": f.agent.id.as_str()})
            .await
            .unwrap(),
        502
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn repeated_failure_at_capacity_audits_once_and_preserves_reserve() {
    let f = Fixture::new(10_000).await;
    for attempt in 0..4 {
        let seconds = seconds_from_rfc3339(MINUTE).unwrap() + attempt * 60;
        let at = rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds));
        let due = rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds + 60));
        let current = if attempt == 0 {
            f.agent.clone()
        } else {
            f.claim(&at).await
        };
        let marker = f
            .store
            .agent_log_entry(&current.id, current.conversation.last_seq)
            .await
            .unwrap();
        let retry = plan_agent_cleanup_capacity_retry(
            &current,
            marker.as_ref(),
            "worker",
            current.operation_lease().unwrap().op_fence,
            &at,
            &due,
        )
        .unwrap();
        assert_eq!(retry.agent_logs.len(), usize::from(attempt == 0));
        scans::isolated_test(async {
            f.store.commit_agent_work(retry.clone()).await.unwrap();
            assert_eq!(
                scans::snapshot(ScanCaller::CapacitySettlement(MajorOpKind::StopAgent), true)[0],
                u64::from(attempt < 2)
            );
        })
        .await;
        assert_eq!(retry.agent.conversation.last_seq, 10_001);
        assert_eq!(retry.agent.work.attempts, attempt as u32 + 1);
    }
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn repeated_failure_then_success_still_appends_and_checks_effect_receipt() {
    let mut f = seeded().await;
    let marker = f
        .store
        .agent_log_entry(&f.agent.id, f.agent.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    f.store
        .commit_agent_work_repeated_failure(
            proposal(&f.agent, &marker, TWO_MINUTES, "2026-09-05T00:03:00Z"),
            None,
        )
        .await
        .unwrap();
    f.agent = f.claim("2026-09-05T00:03:00Z").await;
    let at = "2026-09-05T00:03:00Z";
    let mut done = fixture::stop_publication(&f.agent, at);
    assert_eq!(
        f.store.commit_agent_work(done.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    done.agent
        .work
        .receipts
        .push(fixture::close_receipt(&f.agent, at));
    scans::isolated_test(async {
        f.store.commit_agent_work(done.clone()).await.unwrap();
        assert_eq!(scans::snapshot(CALLER, true)[0], 1);
    })
    .await;
    assert_eq!(
        f.store.get_agent(&f.agent.id).await.unwrap(),
        Some(done.agent.clone())
    );
    assert_eq!(
        f.store
            .agent_log_entry(&f.agent.id, 1_002)
            .await
            .unwrap()
            .unwrap()
            .kind,
        done.agent_logs[0]
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn repeated_failure_unknown_commit_uses_full_receipt_without_appending() {
    let mut f = seeded().await;
    let marker = f
        .store
        .agent_log_entry(&f.agent.id, f.agent.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    f.store
        .commit_agent_work_repeated_failure(
            proposal(&f.agent, &marker, TWO_MINUTES, "2026-09-05T00:03:00Z"),
            None,
        )
        .await
        .unwrap();
    f.agent = f.claim("2026-09-05T00:03:00Z").await;
    let retry = proposal(
        &f.agent,
        &marker,
        "2026-09-05T00:03:00Z",
        "2026-09-05T00:04:00Z",
    );
    let admin = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
        .await
        .unwrap();
    admin.database("admin").run_command(doc! {"configureFailPoint": "failCommand", "mode": {"times": 5},
        "data": {"failCommands": ["commitTransaction"], "appName": &f.app,
            "writeConcernError": {"code": 50, "codeName": "MaxTimeMSExpired", "errmsg": "injected ambiguous commit"}}}).await.unwrap();
    let before = f.complete_reads.load(Ordering::SeqCst);
    let result = f
        .store
        .commit_agent_work_repeated_failure(retry.clone(), None)
        .await;
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    result.unwrap();
    assert_eq!(f.ambiguous_commits.load(Ordering::SeqCst), 5);
    assert_eq!(f.complete_reads.load(Ordering::SeqCst) - before, 1);
    assert_eq!(
        f.store.get_agent(&f.agent.id).await.unwrap(),
        Some(retry.mutation.agent)
    );
    assert_eq!(
        f.store
            .agent_log
            .count_documents(doc! {"agent_id": f.agent.id.as_str()})
            .await
            .unwrap(),
        1_001
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn numbered_cleanup_publishes_first_and_changed_classes_once() {
    use super::cleanup_fixture::{failure_worker, run_numbered_cleanup};
    use crate::sandbox::worker::fenced_timeout::Outcome;
    use layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD;
    use layer3_adapter::AdapterError;

    for operation in [MajorOpKind::StopAgent, MajorOpKind::DeleteAgent] {
        let mut f = Fixture::without_retained_failure(500).await;
        let (worker, receiver) = failure_worker(&mut f, operation).await;
        let id = f.agent.id.clone();
        let initial_head = f.agent.conversation.last_seq;
        let mut head = initial_head;
        let mut previous_tail = None;
        for (error, class, appended) in [
            (
                AdapterError::Unavailable("fixture cleanup transport refused".into()),
                "agent_cleanup_unavailable",
                true,
            ),
            (
                AdapterError::Unavailable("fixture cleanup transport refused again".into()),
                "agent_cleanup_unavailable",
                false,
            ),
            (
                AdapterError::RuntimeLedgerHold("fixture cleanup ledger held".into()),
                AGENT_RUNTIME_LEDGER_HOLD,
                true,
            ),
        ] {
            let before = f.readback.get_agent(&id).await.unwrap().unwrap();
            if let Some(delay) = (UNIX_EPOCH
                + Duration::from_secs(seconds_from_rfc3339(&before.work.ready_at).unwrap()))
            .duration_since(std::time::SystemTime::now())
            .ok()
            {
                tokio::time::sleep(delay).await;
            }
            *receiver.failure.lock().unwrap() = Some(error);
            let (audit, consumed) = scans::isolated_test(reads::isolated_test(async {
                assert_eq!(
                    run_numbered_cleanup(&f, &worker).await.unwrap(),
                    Outcome::RetryScheduled,
                );
                (
                    scans::snapshot(ScanCaller::WorkerPublication(operation), true),
                    reads::snapshot(AGENT_LOG),
                )
            }))
            .await;
            assert_eq!(audit[0], u64::from(appended), "{operation:?}/{class}");
            if appended {
                assert!(consumed[2] >= before.conversation.last_seq);
            } else {
                assert!((1..=2).contains(&consumed[2]));
            }

            let after = f.readback.get_agent(&id).await.unwrap().unwrap();
            let row = f.row().await;
            let retry = row.get_document("agent_control_retry").unwrap();
            assert_eq!(retry.get_str("failure_class").unwrap(), class);
            assert_eq!(after.status, before.status);
            assert_eq!(after.revision, before.revision + 1);
            assert_eq!(after.work.attempts, before.work.attempts + 1);
            assert!(after.work.ready_at > after.updated_at);
            head += u64::from(appended);
            assert_eq!(after.conversation.last_seq, head);
            let marker = f
                .readback
                .agent_log_entry(&id, head)
                .await
                .unwrap()
                .unwrap();
            let content = serde_json::to_value(&marker.kind).unwrap();
            assert_eq!(content["failure"]["class"], class);
            if !appended {
                assert_eq!(previous_tail.as_ref(), Some(&marker));
            }
            previous_tail = Some(marker);
        }
        assert_eq!(
            f.store
                .agent_log
                .count_documents(doc! {"agent_id": id.as_str()})
                .await
                .unwrap(),
            initial_head + 2,
        );
        f.cleanup().await;
    }
}
