use layer2_core::agent_ownership::{AgentPlacementTarget, OwnershipCoordinator};
use layer2_core::sandbox::store::{AgentLogPublicationIdentity, AgentLogStore};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind};
use mongodb::bson::{doc, serialize_to_document, Document};

use crate::store::{skill_result_test_support::enable_segments, MongoSandboxStore};

pub(super) async fn adopt(
    store: &MongoSandboxStore,
    agent: &Agent,
    coordinator: &OwnershipCoordinator,
) {
    enable_segments(store, agent).await;
    let authority = coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        })
        .await
        .expect("read the historical Agent's ownership")
        .expect("claim ownership for fenced history adoption");
    let identity = AgentLogPublicationIdentity {
        key: "restart-adoption".into(),
        appended_at: layer2_core::now_rfc3339(),
        fingerprint: [2; 32],
    };
    authority
        .run(store.append_agent_log_keyed(
            &agent.id,
            &identity,
            AgentLogKind::AvailableCommandsSet {
                commands: Vec::new(),
            },
        ))
        .await
        .unwrap()
        .unwrap();
}

pub(super) async fn retain_unfinished_turn(database: &mongodb::Database, stopped: &Agent) -> u64 {
    // Historical Stop writers could leave an open turn after the receiver stopped.
    // Keep the real Stop acknowledgement and give it that predecessor history.
    let turn = stopped.conversation.last_seq + 1;
    let history = database.collection::<Document>("agent_log");
    for (seq, kind) in [
        (
            turn,
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: turn,
                origin_key: None,
            },
        ),
        (
            turn + 1,
            AgentLogKind::OwnerMessage {
                content: "Retain this test turn".into(),
            },
        ),
    ] {
        let entry: AgentLogEntry = AgentLogEntry {
            agent_id: stopped.id.clone(),
            seq,
            appended_at: stopped.stopped_at.clone().unwrap(),
            kind,
        };
        history
            .insert_one(doc! {
                "_id": format!("{}:{seq:020}", stopped.id),
                "document_schema_version": 1_i64, "agent_id": stopped.id.as_str(),
                "seq": i64::try_from(seq).unwrap(),
                "record": serialize_to_document(&entry).unwrap(),
            })
            .await
            .unwrap();
    }
    let end = i64::try_from(turn + 1).unwrap();
    let agents = database.collection::<Document>("agents");
    assert_eq!(
        agents.update_one(
            doc! {"_id": stopped.id.as_str(), "revision": i64::try_from(stopped.revision).unwrap()},
            doc! {
                "$set": {"last_seq": end, "record.conversation.last_seq": end,
                         "record.conversation.active_turn": i64::try_from(turn).unwrap()},
                "$unset": {"agent_log_integrity_v1": "", "agent_message_checkpoint": ""},
            },
        ).await.unwrap().matched_count,
        1
    );
    turn
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn scoped_owner_stop_appends_one_terminal_entry_in_each_history_format() {
    for segmented in [false, true] {
        Box::pin(check_stop_entry(segmented)).await;
    }
}

async fn check_stop_entry(segmented: bool) {
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::store::skill_result_test_support::assert_format;
    use layer2_core::sandbox::{
        store::{AgentControlStore, AgentControlTarget, AgentStopRequest},
        AgentStatus, AgentStopReason,
    };

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let store = &harness.store;
    let agent = harness.admit("owner-stop-history", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    if segmented {
        let ready = harness.stored(&agent.id).await;
        let adoption_store = store.as_ref().clone().with_segment_adoption_enabled(true);
        adopt(&adoption_store, &ready, &fixture.coordinator).await;
    }
    assert_format(store, &agent.id, segmented).await;
    let ready = harness.stored(&agent.id).await;
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    let entries = store
        .agent_log(&agent.id, ready.conversation.last_seq, 10)
        .await
        .unwrap();
    let [entry] = entries.as_slice() else {
        panic!("expected one Stopped entry, got {entries:?}");
    };
    assert_eq!(entry.seq, ready.conversation.last_seq + 1);
    assert_eq!(entry.seq, stopped.conversation.last_seq);
    assert_eq!(entry.appended_at, stopped.stopped_at.as_deref().unwrap());
    assert_eq!(
        entry.kind,
        AgentLogKind::Stopped {
            reason: AgentStopReason::Owner.as_str().into(),
        }
    );
    assert!(store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .is_some());
    assert_format(store, &agent.id, segmented).await;
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_receipt_transactions() {
    for segmented in [false, true] {
        Box::pin(exercise_receipt_transaction(segmented)).await;
    }
}

async fn exercise_receipt_transaction(segmented: bool) {
    use super::super::RuntimeBoundary;
    use crate::sandbox::agent_process_proof::RestartObservation;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::store::{
        budget_test_fixture::OwnerStopBudgetFixture, skill_result_test_support::assert_format,
    };
    use layer2_core::sandbox::store::{
        AgentControlStore, AgentControlStoreError, AgentControlTarget, AgentRestartRequest,
        AgentStopRequest, SandboxStore, WorkspaceStore, WorktreeStore,
    };
    use layer2_core::sandbox::{
        AgentRestartControl, AgentRestartObservation, AgentRestartService, AgentServiceError,
        AgentStatus, AgentStopReason,
    };
    use layer2_core::{Authorization, Caller, Capability, OperationClaim};
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, SystemTime};

    let receiver = Arc::new(OnceLock::new());
    let capture = receiver.clone();
    let fixture = ScopedDeleteFixture::with_runtime(Some(Box::new(move |backend| {
        let boundary = Arc::new(RuntimeBoundary {
            backend,
            prompts: Arc::default(),
            lose_prompt_response: false,
            stop_receipts: Arc::default(),
            restart_attempts: Default::default(),
            restart_supported: Arc::new(AtomicBool::new(true)),
            replay_restart_history: false,
            touch_sandbox_on_restart: None,
            restarted_sessions: Arc::default(),
        });
        assert!(capture.set(boundary.clone()).is_ok());
        boundary
    })))
    .await;
    let owner = fixture.coordinator.clone();
    let maintenance = tokio::spawn(async move {
        let mut ticks = tokio::time::interval(Duration::from_millis(
            layer2_core::agent_ownership::HEARTBEAT_INTERVAL_MS,
        ));
        loop {
            ticks.tick().await;
            owner.maintain().await.unwrap();
        }
    });
    let receiver = receiver.get().expect("fixture installs the typed receiver");
    let harness = &fixture.harness;
    let store = harness.store.clone();
    let agent = harness.admit("historical-stop-turn", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&agent.id).await;
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);

    let turn = retain_unfinished_turn(&fixture.database, &stopped).await;
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": agent.id.as_str()};
    if segmented {
        let adoption_store = store.as_ref().clone().with_segment_adoption_enabled(true);
        let historical = harness.stored(&agent.id).await;
        adopt(&adoption_store, &historical, &fixture.coordinator).await;
    }
    let historical = harness.stored(&agent.id).await;
    assert_eq!(historical.conversation.active_turn, Some(turn));
    assert_format(&store, &agent.id, segmented).await;
    let budget = OwnerStopBudgetFixture::reserve(&store, &historical, turn).await;
    let service = AgentRestartService::new(
        store.clone(),
        Arc::new(RestartObservation {
            store: store.clone(),
        }),
    );
    let caller = Caller {
        subject: agent.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let parent = store
        .get_sandbox(&historical.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = store
        .get_workspace(&historical.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = store
        .get_worktree(&historical.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let observed_process = RestartObservation {
        store: store.clone(),
    }
    .prove_closed(&historical, &parent, &workspace, &worktree)
    .await
    .unwrap();
    let key = "historical-restart";
    let operation = format!("agent:owner-restart:{}", agent.id);
    let request = AgentRestartRequest {
        target: AgentControlTarget::from(&historical),
        caller: caller.clone(),
        claim: OperationClaim::new(
            caller.subject.clone(),
            operation.clone(),
            format!("{:x}", Sha256::digest(key.as_bytes())),
            Sha256::digest(operation.as_bytes()).into(),
            SystemTime::UNIX_EPOCH,
            Duration::ZERO,
        ),
        observed_process: Some(observed_process),
        requested_at: layer2_core::now_rfc3339(),
    };
    let original = fixture.row(&agent.id).await;
    let proof = original.get_document("owner_stop_acknowledgement").unwrap();
    let mut mismatched = proof.clone();
    mismatched
        .get_document_mut("stop")
        .unwrap()
        .insert("operation_id", "unrelated-stop");
    for (change, expected, transaction_error) in [
        (
            doc! {"$unset": {"owner_stop_acknowledgement": ""}},
            AgentServiceError::RestartTurnUnsettled,
            AgentControlStoreError::RestartEvidenceRequired,
        ),
        (
            doc! {"$set": {"owner_stop_acknowledgement": mismatched}},
            AgentServiceError::ControlConflict,
            AgentControlStoreError::Conflict,
        ),
    ] {
        assert_eq!(
            agents
                .update_one(filter.clone(), change)
                .await
                .unwrap()
                .matched_count,
            1
        );
        let before = fixture.row(&agent.id).await;
        // The supplied observation preceded the receipt change. The transaction
        // must still qualify the current persisted receipt before any writes.
        assert_eq!(
            store.schedule_agent_restart(request.clone()).await,
            Err(transaction_error)
        );
        assert_eq!(
            service.restart(&caller, &agent.id, key).await,
            Err(expected)
        );
        assert_eq!(fixture.row(&agent.id).await, before);
        receiver.assert_restart_not_dispatched();
        budget.assert_held(&store).await;
    }
    assert_eq!(
        agents
            .update_one(filter, doc! {"$set": {"owner_stop_acknowledgement": proof}})
            .await
            .unwrap()
            .matched_count,
        1
    );
    let accepted = store.schedule_agent_restart(request).await.unwrap();
    let restarting = harness.stored(&agent.id).await;
    assert_eq!(restarting.status, AgentStatus::Restarting);
    assert_eq!(restarting.conversation.active_turn, None);
    assert_eq!(
        restarting.conversation.last_seq,
        historical.conversation.last_seq + 1
    );
    assert_eq!(
        restarting.conversation.conversation_id,
        historical.conversation.conversation_id
    );
    budget.assert_settled_once(&store).await;
    assert_eq!(
        service.restart(&caller, &agent.id, key).await.unwrap(),
        accepted
    );
    assert_eq!(harness.stored(&agent.id).await, restarting);
    receiver.assert_restart_not_dispatched();
    budget.assert_settled_once(&store).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Ready);
    assert_eq!(receiver.restart_attempts.load(Ordering::SeqCst), 1);
    receiver.assert_stopped(&harness.runtime, &parent, &stopped);
    receiver.assert_restarted(&harness.runtime, &parent, &stopped, &worktree.path);
    let entries = store
        .agent_log(&agent.id, historical.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(
        entries[0].kind,
        AgentLogKind::TurnInterrupted {
            turn_sequence: turn
        }
    );
    assert_eq!(
        entries
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::TurnInterrupted { .. }))
            .count(),
        1
    );
    budget.assert_settled_once(&store).await;
    maintenance.abort();
    assert!(maintenance.await.unwrap_err().is_cancelled());
    fixture.database.drop().await.unwrap();
}
