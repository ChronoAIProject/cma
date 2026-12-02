use super::*;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::lifecycle::MajorOpKind;

mod legacy_readback;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn cleanup_capacity_retries_preserve_reserve_until_runtime_recovers() {
    verify_capacity_retries(false, 70).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn legacy_byte_capacity_retry_preserves_cleanup_reserve() {
    verify_capacity_retries(true, 3).await;
}

async fn verify_capacity_retries(bytes: bool, attempts: u32) {
    let (client, name) = database("capacity_cleanup_retry").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let ready = ready_conversation_fixture(&store, "capacity_retry").await;
    retain_native_home(&store, &ready).await;
    let ready = fill_normal_capacity(&store, ready, bytes).await;
    let original_head = ready.conversation.last_seq;
    let original_history = fingerprint(&store, &ready.id, original_head).await;
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let control = ScopedControl::new(&ready);
    let mut due = SystemTime::now();
    let mut claim = control.claim(&store, due).await;
    if bytes {
        use crate::store::agent_log_integrity::{parse_integrity, NORMAL_AGENT_LOG_ENTRIES};
        assert!(original_head < NORMAL_AGENT_LOG_ENTRIES);
        let row = store
            .agents
            .find_one(doc! {"_id":ready.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert!(parse_integrity(&row).unwrap().is_none_or(|proof| {
            proof.head_seq != original_head || proof.bound_agent_revision != claim.0.revision
        }));
    }
    let mut tail = store
        .agent_log_entry(&ready.id, original_head)
        .await
        .unwrap()
        .unwrap();
    let original_operation = claim.4.op_id.clone();
    let original_fence = claim.4.originating_fence();

    // The first capacity failure consumes one reserve entry. Exact repeated
    // retries must preserve the original history and the retained marker.
    for attempt in 0..attempts {
        let (current, _, _, _, lease) = &claim;
        assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
        assert_eq!(lease.op_id, original_operation);
        assert_eq!(lease.originating_fence(), original_fence);
        if attempt == 0 && !bytes {
            assert_eq!(
                store
                    .append_agent_log(
                        &ready.id,
                        layer2_core::now_rfc3339(),
                        AgentLogKind::ConversationGap { frames: 1 },
                    )
                    .await,
                Err(SandboxStoreError::AgentLogCapacityExceeded)
            );
            let mut wrong_tail = tail.clone();
            wrong_tail.seq -= 1;
            assert_eq!(
                control
                    .authority
                    .run(store.retry_scoped_agent_control(
                        current,
                        lease,
                        Some(&wrong_tail),
                        "agent_runtime_unavailable",
                        Duration::from_secs(1),
                    ))
                    .await
                    .unwrap(),
                Err(SandboxStoreError::SequenceConflict)
            );
            assert_eq!(
                store.get_agent(&ready.id).await.unwrap().as_ref(),
                Some(current)
            );
        }
        assert_eq!(
            control
                .authority
                .run(store.retry_scoped_agent_control(
                    current,
                    lease,
                    Some(&tail),
                    "agent_runtime_unavailable",
                    Duration::from_secs(1),
                ))
                .await
                .unwrap()
                .unwrap(),
            TransitionOutcome::Applied
        );
        let saved = store.get_agent(&ready.id).await.unwrap().unwrap();
        assert_eq!(saved.status, AgentStatus::Stopping);
        assert_eq!(saved.work.attempts, attempt + 1);
        let mut expected_conversation = current.conversation.clone();
        if attempt == 0 {
            expected_conversation.last_seq += 1;
            tail = layer2_core::sandbox::AgentLogEntry {
                agent_id: ready.id.clone(),
                seq: original_head + 1,
                appended_at: saved.updated_at.clone(),
                kind: AgentLogKind::LifecycleCapacityExhausted {
                    failure: layer2_core::sandbox::TypedFailure {
                        class: layer2_core::sandbox::store::AGENT_LOG_CAPACITY_FAILURE.into(),
                        detail: "Agent history has reached its normal capacity. Cleanup remains pending.".into(),
                    },
                },
            };
            assert_eq!(
                store.agent_log_entry(&ready.id, tail.seq).await.unwrap(),
                Some(tail.clone())
            );
        }
        assert_eq!(saved.conversation, expected_conversation);
        assert_eq!(saved.work.receipts, current.work.receipts);
        assert_eq!(saved.work.cleanup_debt, current.work.cleanup_debt);
        assert_eq!(saved.operation_lease(), Some(lease));
        assert!(saved.work.ready_at > saved.updated_at);
        if attempt == 1 {
            let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
            let row = reopened
                .agents
                .find_one(doc! {"_id": ready.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            let retry = row.get_document("agent_control_retry").unwrap();
            assert_eq!(retry.get_str("operation_id").unwrap(), original_operation);
            assert_eq!(
                retry.get_i64("originating_fence").unwrap(),
                i64::try_from(original_fence).unwrap()
            );
            assert_eq!(
                retry.get_i64("write_fence").unwrap(),
                i64::try_from(lease.op_fence).unwrap()
            );
            assert_eq!(
                retry.get_i64("revision").unwrap(),
                i64::try_from(saved.revision).unwrap()
            );
            assert_eq!(
                retry.get_i64("tail_seq").unwrap(),
                i64::try_from(original_head + 1).unwrap()
            );
            let digest = MongoSandboxStore::agent_control_retry_tail_digest(&tail).unwrap();
            assert_eq!(retry.get("tail_digest"), Some(&Bson::Binary(digest)));
            assert_eq!(
                control
                    .authority
                    .run(store.retry_scoped_agent_control(
                        current,
                        lease,
                        Some(&tail),
                        "agent_runtime_unavailable",
                        Duration::from_secs(1),
                    ))
                    .await
                    .unwrap()
                    .unwrap(),
                TransitionOutcome::Superseded
            );
            assert_eq!(
                store.get_agent(&ready.id).await.unwrap(),
                Some(saved.clone())
            );
        }
        due = SystemTime::UNIX_EPOCH
            + Duration::from_secs(layer2_core::seconds_from_rfc3339(&saved.work.ready_at).unwrap());
        claim = control.claim(&store, due).await;
    }

    settle_stop(&store, &control, &claim).await;
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let stopped = reopened.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    let mut expected_conversation = ready.conversation.clone();
    expected_conversation.last_seq += 2;
    assert_eq!(stopped.conversation, expected_conversation);
    let stop_event = layer2_core::sandbox::AgentLogEntry {
        agent_id: ready.id.clone(),
        seq: original_head + 2,
        appended_at: stopped.stopped_at.clone().unwrap(),
        kind: AgentLogKind::Stopped {
            reason: AgentStopReason::Owner.as_str().into(),
        },
    };
    let receipt = reopened
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        receipt.conversation_id,
        ready.conversation.conversation_id.unwrap()
    );
    assert_eq!(receipt.stop.originating_fence, original_fence);
    assert_eq!(
        fingerprint(&reopened, &ready.id, original_head).await,
        original_history
    );
    assert_eq!(
        reopened
            .agent_log(&ready.id, original_head, 200)
            .await
            .unwrap(),
        vec![tail, stop_event]
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn segmented_retry_uses_active_history_capacity() {
    use crate::store::agent_log_integrity::{NORMAL_AGENT_LOG_BYTES, NORMAL_AGENT_LOG_ENTRIES};
    use crate::store::agent_log_segments::{publication, Head, HEADS};
    use crate::store::sandbox_mongo_integration_tests::capacity_fixtures::fill_to;
    use crate::store::skill_result_test_support::enable_segments;
    use layer2_core::sandbox::store::AgentLogPublicationIdentity;

    for bytes in [false, true] {
        let (client, name) = database("segment_retry_capacity").await;
        let store = MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .with_segment_adoption_enabled(true);
        let ready = ready_conversation_fixture(&store, "segment_retry").await;
        retain_native_home(&store, &ready).await;
        let ready = if bytes {
            fill_to(&store, ready, None, Some(NORMAL_AGENT_LOG_BYTES - 4096)).await
        } else {
            fill_normal_capacity(&store, ready, false).await
        };
        let prefix = fingerprint(&store, &ready.id, ready.conversation.last_seq).await;
        enable_segments(&store, &ready).await;
        let kind = if bytes {
            let mut entry = AgentLogEntry {
                agent_id: ready.id.clone(),
                seq: ready.conversation.last_seq + 1,
                appended_at: NOW.into(),
                kind: AgentLogKind::ToolOutputReported {
                    call_id: "fixture-segment-output".into(),
                    output: layer2_core::sandbox::RecordedToolOutput {
                        text: String::new(),
                        truncated: false,
                    },
                },
            };
            let overhead = log_document(&entry).unwrap().to_vec().unwrap().len();
            if let AgentLogKind::ToolOutputReported { output, .. } = &mut entry.kind {
                output.text = "x".repeat(4096 - overhead);
            }
            entry.kind
        } else {
            AgentLogKind::ConversationGap { frames: 1 }
        };
        let original_tail = store
            .append_agent_log_keyed(
                &ready.id,
                &AgentLogPublicationIdentity {
                    key: "fixture-numbered-retry-segment".into(),
                    appended_at: NOW.into(),
                    fingerprint: publication::request_digest(&kind)
                        .unwrap()
                        .bytes
                        .try_into()
                        .unwrap(),
                },
                kind,
            )
            .await
            .unwrap();
        let current = store.get_agent(&ready.id).await.unwrap().unwrap();
        let heads = client.database(&name).collection::<Document>(HEADS);
        let head = Head::read(
            heads
                .find_one(doc! {"_id":ready.id.as_str()})
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        if bytes {
            assert_eq!(head.active_bytes, NORMAL_AGENT_LOG_BYTES as i64);
            assert!(head.active_count < NORMAL_AGENT_LOG_ENTRIES as i64);
        } else {
            assert_eq!(head.last_seq, NORMAL_AGENT_LOG_ENTRIES as i64 + 1);
            assert_eq!(head.active_ordinal, 1);
            assert_eq!(head.active_count, 1);
        }
        let (control, mut claim) = begin_retry(&store, &current).await;
        let mut tail = original_tail.clone();
        let mut expected = Vec::new();
        for (index, class) in ["agent_runtime_unavailable", "agent_receiver_refused"]
            .into_iter()
            .enumerate()
        {
            let (agent, _, _, _, lease) = &claim;
            let prior = agent.clone();
            assert_eq!(
                control
                    .authority
                    .run(store.retry_scoped_agent_control(
                        agent,
                        lease,
                        Some(&tail),
                        class,
                        Duration::from_secs(1)
                    ))
                    .await
                    .unwrap()
                    .unwrap(),
                TransitionOutcome::Applied
            );
            let saved = store.get_agent(&ready.id).await.unwrap().unwrap();
            assert_eq!(saved.work.attempts, prior.work.attempts + 1);
            assert_eq!(saved.revision, prior.revision + 1);
            assert!(saved.work.ready_at > saved.updated_at);
            assert_eq!(saved.operation_lease(), Some(lease));
            if !bytes || index == 0 {
                assert_eq!(saved.conversation.last_seq, tail.seq + 1);
                tail = if bytes {
                    AgentLogEntry {
                        agent_id: ready.id.clone(), seq: saved.conversation.last_seq,
                        appended_at: saved.updated_at.clone(),
                        kind: AgentLogKind::LifecycleCapacityExhausted {
                            failure: layer2_core::sandbox::TypedFailure {
                                class: layer2_core::sandbox::store::AGENT_LOG_CAPACITY_FAILURE.into(),
                                detail: "Agent history has reached its normal capacity. Cleanup remains pending.".into(),
                            },
                        },
                    }
                } else {
                    retry_failure(&saved, lease, class)
                };
                expected.push(tail.clone());
            } else {
                assert_eq!(saved.conversation, prior.conversation);
            }
            assert_eq!(
                store
                    .agent_log(&ready.id, original_tail.seq, 10)
                    .await
                    .unwrap(),
                expected
            );
            let due = SystemTime::UNIX_EPOCH
                + Duration::from_secs(
                    layer2_core::seconds_from_rfc3339(&saved.work.ready_at).unwrap(),
                );
            claim = control.claim(&store, due).await;
        }
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        assert_eq!(
            reopened
                .agent_log(&ready.id, original_tail.seq, 10)
                .await
                .unwrap(),
            expected
        );
        assert_eq!(
            fingerprint(&reopened, &ready.id, ready.conversation.last_seq).await,
            prefix
        );
        assert_eq!(
            reopened
                .agent_log_entry(&ready.id, original_tail.seq)
                .await
                .unwrap(),
            Some(original_tail)
        );
        client.database(&name).drop().await.unwrap();
    }
}

async fn begin_retry(
    store: &MongoSandboxStore,
    ready: &Agent,
) -> (
    ScopedControl,
    (Agent, Sandbox, Workspace, Worktree, ActiveOpLease),
) {
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let control = ScopedControl::new(ready);
    let claim = control.claim(store, SystemTime::now()).await;
    (control, claim)
}

fn retry_failure(agent: &Agent, lease: &ActiveOpLease, class: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: agent.updated_at.clone(),
        kind: AgentLogKind::ControlOperationFailed {
            op_kind: lease.op_kind,
            op_id: lease.op_id.clone(),
            originating_fence: lease.originating_fence(),
            failure: layer2_core::sandbox::TypedFailure {
                class: class.into(),
                detail:
                    "The cleanup receiver refused the numbered operation. Cleanup remains pending."
                        .into(),
            },
        },
    }
}
