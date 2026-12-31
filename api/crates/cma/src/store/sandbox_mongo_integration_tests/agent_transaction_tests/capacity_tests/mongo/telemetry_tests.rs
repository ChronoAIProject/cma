//! Assert attribution at production caller boundaries, including rejected publications.
use super::*;
use crate::store::agent_log_telemetry::{isolated_test, snapshot, ScanCaller};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::plan_agent_cleanup_capacity_retry;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn complete_scan_callers_distinguish_worker_settlement_proof_and_public_prefix() {
    let (client, name) = database("scan_callers").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = ready_conversation_fixture(&store, "scan_callers").await;
    retain_native_home(&store, &agent).await;
    let agent = fill_normal_capacity(&store, agent, false).await;
    let store = prepare_capacity_fixture(store, &agent).await;
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    isolated_test(async {
        let control = ScopedControl::new(&agent);
        let (current, _, _, _, lease) = control.claim(&store, SystemTime::now()).await;
        let tail = store.agent_log_entry(&current.id, current.conversation.last_seq).await.unwrap();
        let now = SystemTime::now();
        let retry = plan_agent_cleanup_capacity_retry(&current, tail.as_ref(), &lease.owner_member, lease.op_fence,
            &rfc3339_at(now), &rfc3339_at(now + Duration::from_secs(2))).unwrap();
        let mut ordinary = retry.clone();
        ordinary.agent_logs = vec![AgentLogKind::Historical {
            payload: serde_json::json!({"type":"work_step_failed", "step":"close_process", "failure":{"class":"runtime_unavailable", "detail":"retry"}}),
            preparation_failure: None,
        }];
        let caller = ScanCaller::WorkerPublication(MajorOpKind::StopAgent);
        let before = snapshot(caller, true);
        for calls in 1..=2 {
            assert_eq!(control.authority.run(store.commit_agent_work(ordinary.clone())).await.unwrap(), Err(SandboxStoreError::AgentLogCapacityExceeded));
            let scanned = snapshot(caller, true);
            assert_eq!(scanned[0] - before[0], calls);
            assert_eq!(scanned[1] - before[1], calls * current.conversation.last_seq);
        }
        assert_eq!(snapshot(ScanCaller::WorkerPublication(MajorOpKind::RestartAgent), true)[0], 0);
        control.authority.run(store.commit_agent_work(retry.clone())).await.unwrap().unwrap();
        assert_eq!(&snapshot(ScanCaller::CapacitySettlement(MajorOpKind::StopAgent), true)[..2], &[1, current.conversation.last_seq]);
        assert_eq!(retry.agent.conversation.last_seq, current.conversation.last_seq);
        let receipt = crate::store::agent_worker_transaction::PublicationReceipt {
            segmented: None,
            retirement_woken: false,
            agent: retry.agent.clone(),
            worktree: None,
            logs: vec![],
            event: None,
            sign_in_sandbox: None,
        };
        assert!(
            crate::store::agent_worker_reconcile::reconcile_publication(&store, &receipt)
                .await
                .unwrap()
        );
        assert_eq!(
            &snapshot(ScanCaller::UnknownCommitProof, true)[..2],
            &[1, current.conversation.last_seq]
        );
        assert_eq!(store.agent_log_prefix(&agent.id, 2).await.unwrap().len(), 2);
        assert_eq!(
            &snapshot(ScanCaller::PublicWindowPrefix, true)[..2],
            &[0, 0],
            "prepared bounded windows are not complete scans"
        );
        // Disable the local cohort while retaining metadata to exercise the
        // complete public fallback and its failure attribution separately.
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        assert_eq!(store.agent_log_prefix(&agent.id, 2).await.unwrap().len(), 2);
        assert_eq!(
            &snapshot(ScanCaller::PublicWindowPrefix, true)[..2],
            &[1, current.conversation.last_seq]
        );
        store
            .agent_log
            .update_one(
                doc! {"agent_id": agent.id.as_str(), "seq": 1_i64},
                doc! {"$set": {"document_schema_version": 999_i64}},
            )
            .await
            .unwrap();
        assert!(store
            .agent_log_range(&agent.id, current.conversation.last_seq, current.conversation.last_seq, 10)
            .await
            .is_err());
        let failed = snapshot(ScanCaller::PublicWindowPrefix, false);
        assert_eq!(&failed[..2], &[1, 1]);
        assert!(failed[2] > 0);
    })
    .await;
    client.database(&name).drop().await.unwrap();
}

// The retained capacity helper deliberately starts at ConversationOpened.
// Establish a complete legacy history before preparation, preserving its head
// and capacity. This test must exercise a valid, selectable checkpoint.
async fn prepare_capacity_fixture(store: MongoSandboxStore, agent: &Agent) -> MongoSandboxStore {
    for (seq, kind) in [
        (
            1,
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.creation_worktree_id().clone(),
            },
        ),
        (
            2,
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: 1,
            },
        ),
    ] {
        store
            .agent_log
            .replace_one(
                doc! { "agent_id": agent.id.as_str(), "seq": seq as i64 },
                log_document(&AgentLogEntry {
                    agent_id: agent.id.clone(),
                    seq,
                    appended_at: NOW.into(),
                    kind,
                })
                .unwrap(),
            )
            .await
            .unwrap();
    }
    store
        .agents
        .update_one(
            doc! { "_id": agent.id.as_str() },
            doc! { "$unset": { crate::store::agent_log_integrity::INTEGRITY_FIELD: "" } },
        )
        .await
        .unwrap();
    store
        .prepare_bounded_admission(std::slice::from_ref(&agent.id))
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn prepared_capacity_zero_entry_retry_still_refuses_middle_gap() {
    let (client, name) = database("prepared_capacity_gap").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = ready_conversation_fixture(&store, "prepared_capacity_gap").await;
    retain_native_home(&store, &agent).await;
    let agent = fill_normal_capacity(&store, agent, false).await;
    let store = prepare_capacity_fixture(store, &agent).await;
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let control = ScopedControl::new(&agent);
    let (current, _, _, _, lease) = control.claim(&store, SystemTime::now()).await;
    let tail = store
        .agent_log_entry(&current.id, current.conversation.last_seq)
        .await
        .unwrap();
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    let original_lease = lease.clone();
    assert_eq!(
        control
            .authority
            .run(store.retry_scoped_agent_control(
                &current,
                &lease,
                tail.as_ref(),
                "agent_runtime_unavailable",
                Duration::from_secs(1),
            ))
            .await
            .unwrap()
            .unwrap(),
        TransitionOutcome::Applied
    );
    let saved = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        saved.conversation.last_seq,
        current.conversation.last_seq + 1
    );
    let expected_marker = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: saved.conversation.last_seq,
        appended_at: saved.updated_at.clone(),
        kind: AgentLogKind::LifecycleCapacityExhausted {
            failure: layer2_core::sandbox::TypedFailure {
                class: layer2_core::sandbox::store::AGENT_LOG_CAPACITY_FAILURE.into(),
                detail: "Agent history has reached its normal capacity. Cleanup remains pending."
                    .into(),
            },
        },
    };
    assert_eq!(
        store
            .agent_log_entry(&agent.id, saved.conversation.last_seq)
            .await
            .unwrap(),
        Some(expected_marker.clone())
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let (current, _, _, _, lease) = control.claim(&store, SystemTime::now()).await;
    assert_eq!(current.conversation.last_seq, expected_marker.seq);
    assert_eq!(current.operation_lease(), Some(&lease));
    // A restarted store has no local retry audit, even with the bounded cohort enabled.
    let store = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .with_fleet_log_percentage(100)
        .with_bounded_close_retries(true);
    assert!(!store.retry_audits.recent(&current));
    let before = store
        .agents
        .find_one(doc! { "_id": agent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert!(
        crate::store::agent_log_integrity::parse_integrity(&before)
            .unwrap()
            .unwrap()
            .semantic
            .valid
    );
    assert!(!before.contains_key(crate::store::agent_log_integrity::QUARANTINE_FIELD));
    let retry_receipt = before.get_document("agent_control_retry").unwrap();
    assert_eq!(
        retry_receipt.get_str("operation_id").unwrap(),
        original_lease.op_id
    );
    assert_eq!(
        retry_receipt.get_i64("originating_fence").unwrap(),
        i64::try_from(original_lease.originating_fence()).unwrap()
    );
    assert_eq!(
        retry_receipt.get_i64("write_fence").unwrap(),
        i64::try_from(original_lease.op_fence).unwrap()
    );
    assert_eq!(
        retry_receipt.get_i64("published_tail_seq").unwrap(),
        i64::try_from(expected_marker.seq).unwrap()
    );
    let digest = MongoSandboxStore::agent_control_retry_tail_digest(&expected_marker).unwrap();
    assert_eq!(
        retry_receipt.get("published_tail_digest"),
        Some(&Bson::Binary(digest))
    );
    assert_eq!(
        store
            .agent_log
            .delete_one(doc! { "agent_id": agent.id.as_str(), "seq": 500_i64 })
            .await
            .unwrap()
            .deleted_count,
        1
    );
    isolated_test(async {
        assert_eq!(
            control
                .authority
                .run(store.retry_scoped_agent_control(
                    &current,
                    &lease,
                    Some(&expected_marker),
                    "agent_runtime_unavailable",
                    Duration::from_secs(2),
                ))
                .await
                .unwrap(),
            Err(SandboxStoreError::SequenceConflict)
        );
        assert_eq!(
            snapshot(
                ScanCaller::CapacitySettlement(MajorOpKind::StopAgent),
                false
            )[0],
            1
        );
    })
    .await;
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(current));
    let after = store
        .agents
        .find_one(doc! { "_id": agent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert!(after.contains_key(crate::store::agent_log_integrity::QUARANTINE_FIELD));
    assert_eq!(
        after.get_document("agent_control_retry").unwrap(),
        retry_receipt
    );
    assert!(matches!(
        store.agent_log_entry(&agent.id, expected_marker.seq).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    let retained_marker = store
        .agent_log
        .find_one(doc! {
            "agent_id": agent.id.as_str(), "seq": i64::try_from(expected_marker.seq).unwrap(),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        cma_core_store::agent_log_codec::read_entry(&retained_marker).unwrap(),
        expected_marker
    );
    assert_eq!(
        before.get(crate::store::agent_log_integrity::INTEGRITY_FIELD),
        after.get(crate::store::agent_log_integrity::INTEGRITY_FIELD)
    );
    client.database(&name).drop().await.unwrap();
}
