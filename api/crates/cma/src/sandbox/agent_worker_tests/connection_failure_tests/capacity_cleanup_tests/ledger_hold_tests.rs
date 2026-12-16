use super::direct_retry_tests::{make_retry_due, Fixture};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::connection_recovery_cases::RetainedConnectionFixture;
use crate::sandbox::agent_worker_tests::ledger_hold_tests::{self as hold, ReceiverEffect};
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{AgentMessageCheckpoint, SandboxStoreError};
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateOutcome};

fn ledger_hold() -> AdapterError {
    AdapterError::RuntimeLedgerHold("synthetic receiver ledger hold".into())
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ledger_hold_mongo_all_paths_preserve_pending_work_at_full_history_and_takeover() {
    for (operation, effect, terminal) in [
        (MajorOpKind::StartAgent, ReceiverEffect::Open, None),
        (
            MajorOpKind::StopAgent,
            ReceiverEffect::Stop,
            Some(AgentStatus::Stopped),
        ),
        (
            MajorOpKind::DeleteAgent,
            ReceiverEffect::Purge,
            Some(AgentStatus::Deleted),
        ),
    ] {
        let (scope, receiver) = hold::scoped_receiver().await;
        let (initial, origin) =
            hold::prepare_control(&scope, "full-history-ledger-hold", operation).await;
        let h = &scope.harness;
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let full = fill_history(&client, scope.database.name(), h, &initial.id).await;
        let parent = h.store.get_sandbox(&initial.sandbox_id).await.unwrap();
        let candidate = scope.candidate(&initial.id).await;
        let requests_before = receiver.mutations().len();
        let mut last_fence = origin.op_fence;
        for (index, delay) in [30, 60, 120, 240, 300].into_iter().enumerate() {
            scope.coordinator.maintain().await.unwrap();
            receiver.refuse(effect, ledger_hold());
            assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
            let held = h.stored(&initial.id).await;
            let lease = scope.lease(&initial.id).await;
            assert_eq!(held.status, full.status);
            if operation == MajorOpKind::StartAgent {
                assert_eq!(held.conversation, full.conversation);
            } else {
                assert_capacity_retry(&full, &held);
                assert_capacity_marker(&h.store, &held).await;
            }
            assert_eq!(held.work.receipts, full.work.receipts);
            assert_eq!(held.work.cleanup_debt, full.work.cleanup_debt);
            assert_eq!(held.work.attempts, index as u32 + 1);
            assert_eq!(lease.op_id, origin.op_id);
            assert_eq!(lease.originating_fence(), origin.originating_fence());
            assert!(index == 0 || lease.op_fence > last_fence);
            last_fence = lease.op_fence;
            if operation == MajorOpKind::StartAgent {
                // StartAgent uses the numbered foreground retry scheduler.
                let due = mongodb::bson::DateTime::parse_rfc3339_str(&held.work.ready_at)
                    .unwrap()
                    .timestamp_millis();
                assert!(lease.lease_until_ms <= due);
                assert!(due <= mongodb::bson::DateTime::now().timestamp_millis() + 250);
            } else {
                assert_eq!(
                    layer2_core::seconds_from_rfc3339(&held.work.ready_at).unwrap()
                        - layer2_core::seconds_from_rfc3339(&held.updated_at).unwrap(),
                    delay
                );
                assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Idle);
            }
            assert_eq!(
                h.store.get_sandbox(&initial.sandbox_id).await.unwrap(),
                parent
            );
            make_retry_due(&scope, &initial.id).await;
        }
        let requests = receiver.mutations();
        let identities: Vec<_> = requests[requests_before..]
            .iter()
            .map(hold::request_identity)
            .collect();
        assert_eq!(identities.len(), 5);
        for pair in identities.windows(2) {
            assert!(pair[0].0 < pair[1].0);
            assert_eq!((&pair[0].1, &pair[0].2), (&pair[1].1, &pair[1].2));
        }
        if let Some(terminal) = terminal {
            assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
            let advanced = h.stored(&initial.id).await;
            assert_eq!(advanced.status, terminal);
            assert_eq!(advanced.work.attempts, 0);
            assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Idle);
        }
        scope.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ledger_hold_mongo_keeps_active_turn_partial_answer_and_output_receipt() {
    use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;

    let (scope, receiver) = hold::scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let h = &fixture.scope.harness;
    let mut active = fixture.ready("retained-ledger-hold").await;
    let id = active.id.clone();
    let revision = active.revision;
    active.status = AgentStatus::Working;
    active.conversation.active_turn = Some(active.conversation.last_seq);
    active.revision += 1;
    h.store.save_agent(revision, active).await.unwrap();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(uri).await.unwrap();
    let current = fill_history(&client, fixture.scope.database.name(), h, &id).await;
    let target = Harness::target(&current);
    let fence = fixture.settled_fence(&id).await;
    let row = fixture.scope.row(&id).await;
    let attachment = row.get_document("runtime_attachment").unwrap();
    let mut assembly = serde_json::to_value(AgentMessageAssembly::default()).unwrap();
    assembly["message_id"] = serde_json::json!("synthetic-message");
    assembly["content"] = serde_json::json!("synthetic partial output");
    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: uuid::Uuid::new_v4().to_string(),
        update_fingerprint: "a".repeat(64),
        output: Some(layer3_adapter::RuntimeOutputSource {
            stream_id: ScopedDeleteFixture::startup_output_stream(attachment, &id).to_string(),
            cursor: 17,
            native_conversation_id: current.conversation.conversation_id.clone().unwrap(),
            payload_sha256: "b".repeat(64),
        }),
        native_conversation_id: current.conversation.conversation_id.clone().unwrap(),
        runtime_generation: current.conversation.runtime_generation.unwrap(),
        active_turn: current.conversation.active_turn,
        after_seq: current.conversation.last_seq,
        assembly: serde_json::from_value(assembly).unwrap(),
        outcome: AgentUpdateOutcome {
            appended: vec![],
            turn_closed: false,
        },
    };
    let owner = fixture.scope.coordinator.local(&id).await.unwrap();
    owner
        .run(
            h.store
                .commit_agent_message_update(current.clone(), None, checkpoint.clone(), None),
        )
        .await
        .unwrap()
        .unwrap();
    h.registry.detach_owner(&owner.token);
    assert!(!h.registry.target_is_attached(&target));
    let startup = receiver.count(ReceiverEffect::Attach);
    assert_eq!(startup, 1);
    for attempt in 1..=3 {
        receiver.refuse(ReceiverEffect::Attach, ledger_hold());
        let attached = fixture.reconcile().await;
        assert!(!matches!(attached, Ok(count) if count > 0));
        assert_eq!(receiver.count(ReceiverEffect::Attach), startup + attempt);
        let held = h.stored(&id).await;
        assert_eq!(held, current);
        assert!(held.conversation.active_turn.is_some());
        assert_eq!(fixture.settled_fence(&id).await, fence);
        assert!(h.registry.resolve(&target).is_none());
        let actual = h
            .store
            .agent_message_checkpoint(&id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(actual.output, checkpoint.output);
        assert_eq!(actual.assembly, checkpoint.assembly);
        assert_eq!(actual.active_turn, checkpoint.active_turn);
        assert_eq!(
            actual.native_conversation_id,
            checkpoint.native_conversation_id
        );
        assert_eq!(actual.after_seq, held.conversation.last_seq);
    }
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert!(h.registry.resolve(&target).is_some());
    assert_eq!(receiver.count(ReceiverEffect::Attach), startup + 4);
    assert_eq!(h.stored(&id).await, current);
    assert_eq!(
        h.store.agent_message_checkpoint(&id).await.unwrap(),
        Some(checkpoint)
    );
    assert_eq!(fixture.settled_fence(&id).await, fence);
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ledger_hold_mongo_refuses_unproved_empty_retry_changed_state_and_stale_lease() {
    let fixture = Fixture::new().await;
    let initial = fixture.pending(MajorOpKind::StopAgent).await;
    let claimed = fixture.claim(&initial.id).await;
    let store = &fixture.scope.harness.store;
    let row = fixture.scope.row(&initial.id).await;
    assert_eq!(
        claimed
            .authority
            .run(store.retry_scoped_agent_control(
                &claimed.agent,
                &claimed.lease,
                None,
                "runtime_ledger_hold",
                Duration::from_secs(30),
            ))
            .await
            .unwrap(),
        Err(SandboxStoreError::SequenceConflict),
    );
    for changed in [
        {
            let mut proposal = claimed.clone();
            proposal.agent.conversation.active_turn = Some(1);
            proposal
        },
        {
            let mut proposal = claimed.clone();
            proposal.agent.work.attempts += 1;
            proposal
        },
    ] {
        assert_eq!(
            fixture.retry(store, &changed).await,
            Ok(TransitionOutcome::Superseded)
        );
        assert_eq!(fixture.scope.row(&initial.id).await, row);
    }

    make_retry_due(&fixture.scope, &initial.id).await;
    let replacement = fixture.claim(&initial.id).await;
    assert!(replacement.lease.op_fence > claimed.lease.op_fence);
    let successor = fixture.scope.row(&initial.id).await;
    assert_eq!(
        fixture.retry(store, &claimed).await.unwrap(),
        TransitionOutcome::StaleFence,
    );
    assert_eq!(fixture.scope.row(&initial.id).await, successor);
    fixture.cleanup().await;
}
