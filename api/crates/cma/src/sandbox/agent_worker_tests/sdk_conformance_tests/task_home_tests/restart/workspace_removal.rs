use super::*;
use crate::sandbox::agent_process_proof::RestartObservation;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::store::budget_test_fixture::OwnerStopBudgetFixture;
use crate::store::skill_result_test_support::{assert_format, enable_segments};
use layer2_core::sandbox::store::{AgentLogPublicationIdentity, WorkspaceAdmissionStore as _};
use layer2_core::sandbox::{
    AgentLogProjectionState, AgentMessageAssembly, AgentRestartControl, AgentRestartService,
    AgentServiceError, AgentUpdateRecorder as _, DurableAgentUpdateRecorder,
};
use layer2_core::Caller;
use layer3_adapter::{ContentChunk, SessionUpdate};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn workspace_removal_settles_active_turn_and_preserves_single_terminal_event_on_replay() {
    for segmented in [false, true] {
        Box::pin(exercise_workspace_removal(segmented)).await;
    }
}

async fn exercise_workspace_removal(segmented: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let name = format!("cma_ws_remove_settle_{}", uuid::Uuid::new_v4().simple());
    let mut options = mongodb::options::ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(name.clone());
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&name);
    crate::store::MongoOperationStore::open_for_test(&client, database.name())
        .await
        .unwrap();
    let store = Arc::new(
        MongoSandboxStore::open(&client, database.name())
            .await
            .unwrap()
            .with_segment_adoption_enabled(segmented),
    );
    let skills = Arc::new(EmptyAgentSkillResolver);
    let mut harness =
        Harness::with_store_services_home(store.clone(), skills.clone(), 1, None, true).await;
    let mut sandbox = store
        .get_sandbox(&harness.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    sandbox.credential.current.as_mut().unwrap().expires_at =
        rfc3339_at(SystemTime::now() + Duration::from_secs(3600));
    sandbox.revision += 1;
    store
        .save_sandbox(sandbox.revision - 1, sandbox.clone())
        .await
        .unwrap();

    let close_proofs = Arc::new(AtomicUsize::new(0));
    let restart_supported = Arc::new(AtomicBool::new(true));
    let adapter = Arc::new(skill_home::with_bound_home(
        CodexAdapter::new(
            Arc::new(RuntimeBoundary {
                backend: harness.backend.clone(),
                prompts: Arc::new(Mutex::new(Vec::new())),
                lose_prompt_response: false,
                close_proofs: Some(close_proofs.clone()),
                restart_supported: restart_supported.clone(),
                close_refusal: Arc::new(Mutex::new(None)),
                replay_restart_history: false,
                touch_sandbox_on_restart: None,
                restarted_session: Mutex::default(),
            }),
            CodexSandboxSpec::default(),
        ),
        sandbox.lifecycle.home.as_deref().unwrap(),
    ));
    harness.adapter = adapter.clone();
    let operations = AgentOperationService::new(store.clone(), harness.registry.clone());
    let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
    config.owner_stop_settlement_enabled = true;
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
            skills,
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: operations.clone(),
        },
        config,
    );
    harness.now = SystemTime::now();

    let agent = harness
        .admit("workspace-removal-active-turn", Vec::new())
        .await;
    let ready = harness.drive_ready(&agent.id).await;
    if segmented {
        enable_segments(&store, &ready).await;
        let marker = AgentLogKind::WorkStepCompleted {
            step: AgentWorkStep::None,
        };
        let identity = AgentLogPublicationIdentity {
            key: "ws-removal-adoption".into(),
            appended_at: layer2_core::now_rfc3339(),
            fingerprint: [7; 32],
        };
        store
            .append_agent_log_keyed(&ready.id, &identity, marker)
            .await
            .unwrap();
    }
    assert_format(&store, &ready.id, segmented).await;

    let caller = Caller {
        subject: ready.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    operations
        .send_message(
            &caller,
            &ready.id,
            "Stream a reply before workspace deletion".into(),
        )
        .await
        .unwrap();
    let working = harness.stored(&agent.id).await;
    let turn = working.conversation.active_turn.expect("active turn");
    assert_eq!(working.status, AgentStatus::Working);

    let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
        store.clone(),
        Arc::default(),
        None,
        false,
        false,
        None,
        true,
    );
    let recorded = recorder
        .record_update(
            &agent.id,
            1,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(ContentChunk::new(
                ContentBlock::from("partial streamed reply"),
            ))),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    assert!(recorded.appended.iter().any(|entry| matches!(
        &entry.kind,
        AgentLogKind::AgentMessageDelta { offset: 0, content } if content == "partial streamed reply"
    )));
    let working = harness.stored(&agent.id).await;
    let budget = OwnerStopBudgetFixture::reserve(&store, &working, turn).await;

    let now = SystemTime::now();
    let removing = store
        .begin_workspace_removal(
            &harness.workspace.id,
            &harness.workspace.owner,
            rfc3339_at(now),
        )
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);

    let ws_worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
        },
        WorkspaceWorkerConfig::new("workspace-removal", DEPLOYMENT_ID),
    );
    assert!(ws_worker.run_one(&harness.workspace.id, now).await.unwrap());
    assert_eq!(
        harness.stored(&agent.id).await.requested_stop_reason,
        Some(AgentStopReason::Owner)
    );

    // FenceInteraction -> CloseProcess -> PublishStopped must settle the active turn
    // before Workspace removal can schedule Agent deletion.
    for _ in 0..3 {
        harness.run(&agent.id, now).await;
    }
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.conversation.active_turn, None);
    assert_eq!(close_proofs.load(Ordering::SeqCst), 1);
    budget.assert_settled_once(&store).await;

    // AdmitRestart must stay strictly Ready-only while the Workspace is Removing.
    let restart = AgentRestartService::new(
        store.clone(),
        Arc::new(RestartObservation {
            adapter: adapter.clone(),
            deployment_id: DEPLOYMENT_ID.into(),
        }),
    );
    assert_eq!(
        restart.restart(&caller, &agent.id, "reject-removing").await,
        Err(AgentServiceError::ControlConflict)
    );
    assert_eq!(close_proofs.load(Ordering::SeqCst), 1);

    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let at = SystemTime::now();
            ws_worker.run_one(&harness.workspace.id, at).await.unwrap();
            let workspace = store
                .get_workspace(&harness.workspace.id)
                .await
                .unwrap()
                .unwrap();
            if workspace.status == WorkspaceStatus::Removed {
                break;
            }
            harness.worker.run_one(&agent.id, at).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("workspace removal did not complete");

    let deleted = harness.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.work.step, AgentWorkStep::None);
    assert_eq!(deleted.conversation.active_turn, None);
    assert_eq!(
        store
            .get_worktree(&deleted.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    budget.assert_settled_once(&store).await;

    let log_after_removal = store.agent_log(&agent.id, 0, 100).await.unwrap();
    let interrupted_positions: Vec<_> = log_after_removal
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            matches!(
                entry.kind,
                AgentLogKind::TurnInterrupted { turn_sequence } if turn_sequence == turn
            )
            .then_some(idx)
        })
        .collect();
    assert_eq!(interrupted_positions.len(), 1);
    let stopped_pos = log_after_removal
        .iter()
        .position(|entry| matches!(entry.kind, AgentLogKind::Stopped { .. }))
        .expect("Stopped event");
    let deleted_pos = log_after_removal
        .iter()
        .position(|entry| matches!(entry.kind, AgentLogKind::Deleted))
        .expect("Deleted event");
    assert!(interrupted_positions[0] < stopped_pos);
    assert!(stopped_pos < deleted_pos);
    assert!(log_after_removal.iter().any(|entry| matches!(
        &entry.kind,
        AgentLogKind::AgentMessage { content } if content == "partial streamed reply"
    )));

    let mut projection = AgentLogProjectionState::default();
    for entry in &log_after_removal {
        projection
            .observe(
                &deleted,
                entry,
                AgentLogProjectionState::queued_owner(entry),
            )
            .unwrap();
    }
    projection.validate_aggregate(&deleted).unwrap();

    let service = router(&harness, &database, &client).await;
    let transcript_before: Value = serde_json::from_str(
        &cross_interface_tests::read(&service, &format!("/api/v1/agents/{}/transcript", agent.id))
            .await,
    )
    .unwrap();
    let turns = transcript_before["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1, "{transcript_before}");
    assert_eq!(
        turns[0]["outcome"]["type"], "interrupted",
        "{transcript_before}"
    );
    assert_eq!(
        turns[0]["agent_messages"],
        json!(["partial streamed reply"]),
        "{transcript_before}"
    );
    let mut read_context = v2_tests::context(&ready.owner);
    read_context.caller = caller.clone();
    let reads = layer2_core::sandbox::AgentReadService::new(
        store.clone(),
        Arc::new(UnavailableSandboxResources),
    )
    .with_resource_access(Arc::new(ResourceAccessService::new(
        store.clone(),
        Arc::new(PersonalAuthority),
    )));
    let stream_auth = reads
        .authorize_event_stream(&read_context, None, &agent.id)
        .await
        .unwrap();
    let head_before = reads.event_stream_header(&stream_auth).await.unwrap();
    assert_eq!(head_before.active_turn, None);
    assert_eq!(head_before.head, deleted.conversation.last_seq);

    // Repeating removal and reopening the retained conversation must preserve
    // the exact single terminal event without publishing another one.
    let replay_now = SystemTime::now();
    let repeated = store
        .begin_workspace_removal(
            &harness.workspace.id,
            &harness.workspace.owner,
            rfc3339_at(replay_now),
        )
        .await
        .unwrap();
    assert_eq!(repeated.status, WorkspaceStatus::Removed);
    assert!(!ws_worker
        .run_one(&harness.workspace.id, replay_now)
        .await
        .unwrap());
    assert_eq!(
        store.agent_log(&agent.id, 0, 100).await.unwrap(),
        log_after_removal
    );
    let transcript_after: Value = serde_json::from_str(
        &cross_interface_tests::read(&service, &format!("/api/v1/agents/{}/transcript", agent.id))
            .await,
    )
    .unwrap();
    let head_after = reads.event_stream_header(&stream_auth).await.unwrap();
    assert_eq!(transcript_after, transcript_before);
    assert_eq!(head_after, head_before);
    database.drop().await.unwrap();
}
