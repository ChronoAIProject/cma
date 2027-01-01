use super::*;
use crate::sandbox::agent_process_proof::RestartObservation;
use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;
use layer2_core::sandbox::AgentServiceError;

#[path = "owner_stop_history.rs"]
mod history;
#[path = "owner_stop_replay.rs"]
mod replay;
#[path = "owner_stop_scheduler.rs"]
mod scheduler;

pub(super) async fn start_owner_fixture(
    store: &MongoSandboxStore,
    instance: &str,
) -> (
    Arc<layer2_core::agent_ownership::OwnershipCoordinator>,
    tokio::task::JoinSet<()>,
) {
    let owner = scheduler::register(store, instance).await;
    let mut heartbeat = tokio::task::JoinSet::new();
    scheduler::serve(&mut heartbeat, owner.clone());
    (owner, heartbeat)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn owner_stop_without_capability_then_restart_with_retained_history() {
    for segmented in [false, true] {
        Box::pin(exercise_owner_stop_restart(
            false, segmented, false, None, false,
        ))
        .await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn historical_owner_stop_restart_settles_turn_and_budget_once() {
    history::exercise_receipt_transactions().await;
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn historical_owner_stop_requires_close_proof_then_restarts_with_one_terminal_event() {
    for segmented in [false, true] {
        Box::pin(exercise_owner_stop_restart(
            true, segmented, false, None, false,
        ))
        .await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn owner_restart_publishes_ready_after_sandbox_activity() {
    for segmented in [false, true] {
        Box::pin(exercise_owner_stop_restart(
            false, segmented, true, None, false,
        ))
        .await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at an isolated local replica set"]
async fn owner_stop_from_peer_ingress_settles_via_scheduler_then_restarts() {
    for segmented in [false, true] {
        for fault in [
            scheduler::Fault::OwnershipConflict,
            scheduler::Fault::LostCommitReply,
        ] {
            Box::pin(exercise_owner_stop_restart(
                false,
                segmented,
                false,
                Some(fault),
                false,
            ))
            .await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn owner_restart_attaches_with_stored_permission_then_resends_full_settings() {
    Box::pin(exercise_owner_stop_restart(false, false, false, None, true)).await;
}

async fn exercise_owner_stop_restart(
    historical: bool,
    segmented: bool,
    touch_sandbox: bool,
    scheduler_fault: Option<scheduler::Fault>,
    pin_restart_settings: bool,
) {
    use crate::store::budget_test_fixture::OwnerStopBudgetFixture;
    use crate::store::skill_result_test_support::assert_format;
    use layer2_core::sandbox::store::AgentStopRequest;
    use layer2_core::sandbox::{AgentRestartControl, AgentRestartService};
    use layer2_core::Caller;
    use mongodb::bson::{doc, Document};

    let uri = std::env::var(if scheduler_fault.is_some() {
        "CHRONO_TEST_MONGODB_FAILPOINT_URI"
    } else {
        "CHRONO_TEST_MONGODB_URI"
    })
    .unwrap();
    let name = format!("cma_owner_stop_restart_{}", uuid::Uuid::new_v4().simple());
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let causal_stop_read = Arc::new(AtomicBool::new(false));
    if matches!(scheduler_fault, Some(scheduler::Fault::LostCommitReply)) {
        use mongodb::event::{command::CommandEvent, EventHandler};
        let observed = causal_stop_read.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if event.command_name == "find"
                    && event
                        .command
                        .get_document("filter")
                        .is_ok_and(|filter| filter.contains_key("agent_stop_finality"))
                    && event.command.get_document("readConcern").is_ok_and(|read| {
                        read.get_str("level").ok() == Some("majority")
                            && read.get_timestamp("afterClusterTime").is_ok()
                    })
                {
                    observed.store(true, Ordering::SeqCst);
                }
            }
        }));
    }
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&name);
    crate::store::MongoOperationStore::open_for_test(&client, database.name())
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap()
        .with_segment_adoption_enabled(segmented && !historical);
    let store = Arc::new(
        store
            .enable_agent_ownership("stop-worker".into())
            .await
            .unwrap(),
    );
    let coordinator = if matches!(scheduler_fault, Some(scheduler::Fault::LostCommitReply)) {
        // Confine lost commit replies to the Stop writer. Releasing ownership
        // after the causal read is a separate transaction on the same database.
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        scheduler::register(&store.with_isolated_client(&client), "stop-worker").await
    } else {
        scheduler::register(&store, "stop-worker").await
    };
    let mut maintenance = tokio::task::JoinSet::new();
    // The peer case starts its heartbeat after the targeted transaction failpoint is disarmed.
    if scheduler_fault.is_none() {
        scheduler::serve(&mut maintenance, coordinator.clone());
    }
    let skills = Arc::new(EmptyAgentSkillResolver);
    let mut harness =
        Harness::with_store_services_home(store.clone(), skills.clone(), 1, None, true).await;
    harness.registry.install_ownership(coordinator.clone());
    let mut sandbox = store
        .get_sandbox(&harness.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode([9_u8; 32]);
    let encryption = crate::store::AuthEncryptionKey::from_base64(&encoded).unwrap();
    let access_tools = crate::store::MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &encryption,
    )
    .unwrap();
    sandbox.credential.current.as_mut().unwrap().expires_at =
        rfc3339_at(SystemTime::now() + Duration::from_secs(3600));
    sandbox.revision += 1;
    store
        .save_sandbox(sandbox.revision - 1, sandbox.clone())
        .await
        .unwrap();
    let restart_supported = Arc::new(AtomicBool::new(false));
    let runtime_boundary = Arc::new(RuntimeBoundary {
        backend: harness.backend.clone(),
        prompts: Arc::default(),
        lose_prompt_response: false,
        stop_receipts: Arc::default(),
        restart_attempts: AtomicUsize::default(),
        restart_supported: restart_supported.clone(),
        replay_restart_history: !historical,
        touch_sandbox_on_restart: touch_sandbox.then(|| (store.clone(), sandbox.id.clone())),
        restarted_sessions: Arc::default(),
    });
    let adapter = Arc::new(skill_home::with_bound_home(
        CodexAdapter::new(runtime_boundary.clone(), CodexSandboxSpec::default())
            .with_access_tools(access_tools),
        sandbox.lifecycle.home.as_deref().unwrap(),
    ));
    harness.adapter = adapter.clone();
    let operations = AgentOperationService::new(store.clone(), harness.registry.clone());
    let config = AgentWorkerConfig::new(&coordinator.instance_id, DEPLOYMENT_ID)
        .with_ownership(Some(coordinator.clone()));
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
    harness
        .worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: harness.worker.mongo_controls(store.clone()),
                connections: harness.worker.scoped_connections(store.clone()),
            },
            store.scoped_agent_startup_writes().unwrap(),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    harness.now = SystemTime::now();
    let agent = harness
        .admit("owner-stop-without-restart", Vec::new())
        .await;
    let mut ready = harness.drive_ready(&agent.id).await;
    if pin_restart_settings {
        use layer2_core::{profiles::PermissionLevel, sandbox::AgentSettings};
        let permission_mode = match ready.profile.content.permission_level {
            PermissionLevel::Guarded => PermissionLevel::Autonomous,
            PermissionLevel::Autonomous => PermissionLevel::Guarded,
        };
        let settings = AgentSettings {
            model: "fixture-restart-model".into(),
            permission_mode,
            reasoning_effort: layer2_core::profiles::ThinkingEffort::XHigh,
            system_prompt: Some("Keep the existing instructions.".into()),
        };
        // Install the settled settings before exercising the real Restart path.
        let write = database
            .collection::<Document>("agents")
            .update_one(
                doc! {"_id": ready.id.as_str(), "revision": i64::try_from(ready.revision).unwrap()},
                doc! {"$set": {
                    "record.conversation.settings": mongodb::bson::serialize_to_bson(&settings).unwrap()
                }},
            )
            .await
            .unwrap();
        assert_eq!(write.modified_count, 1);
        ready = harness.stored(&agent.id).await;
    }
    let authority = coordinator
        .local(&agent.id)
        .await
        .expect("worker owns the live Agent");
    let tool_records = database.collection::<Document>("agent_access_tools");
    let original_open = ready.work.original_open.as_ref().unwrap();
    let original_tool = tool_records
        .find_one(doc! {
            "agent_id": agent.id.as_str(),
            "record.request.operation_id": original_open.operation_id.as_str(),
            "record.conversation": ready.conversation.conversation_id.as_deref().unwrap(),
        })
        .await
        .unwrap()
        .expect("the original Open installed the managed access tool");
    if segmented && !historical {
        history::adopt(&store, &ready, &coordinator).await;
    }
    assert_format(&store, &ready.id, segmented && !historical).await;
    let caller = Caller {
        subject: ready.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let working = if historical {
        ready.clone()
    } else {
        let send = operations.send_message(&caller, &ready.id, "Retain this test turn".into());
        authority.run(send).await.unwrap().unwrap();
        let working = harness.stored(&agent.id).await;
        assert_eq!(working.status, AgentStatus::Working);
        working
    };
    let live_turn = working.conversation.active_turn;
    let worktree = store
        .get_worktree(&working.worktree_id)
        .await
        .unwrap()
        .unwrap();
    if let Some(fault) = scheduler_fault {
        let turn = live_turn.unwrap();
        let budget = OwnerStopBudgetFixture::reserve(&store, &working, turn).await;
        scheduler::exercise(
            (&client, &database),
            &harness,
            &working,
            &caller,
            &sandbox,
            &coordinator,
            &runtime_boundary,
            &budget,
            fault,
        )
        .await;
        if matches!(fault, scheduler::Fault::LostCommitReply) {
            assert!(
                causal_stop_read.load(Ordering::SeqCst),
                "lost Stop commit requires a causal majority read"
            );
        }
        runtime_boundary.assert_restarted(&harness.runtime, &sandbox, &working, &worktree.path);
        // Confirm the durable interruption is published once after scheduler recovery.
        let history = store.agent_log(&agent.id, 0, 100).await.unwrap();
        assert_eq!(
            history
                .iter()
                .filter(|row| matches!(row.kind, AgentLogKind::Stopped { .. }))
                .count(),
            1,
        );
        assert_eq!(
            history.iter().filter(|row| matches!(
                row.kind, AgentLogKind::TurnInterrupted { turn_sequence, .. } if turn_sequence == turn
            )).count(),
            1,
        );
        database.drop().await.unwrap();
        return;
    }
    let now = SystemTime::now();
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&working),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();
    harness.run(&agent.id, now).await;
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert!(stopped.conversation.active_turn.is_none());
    let (stopped, turn, budget) = if historical {
        let turn = history::retain_unfinished_turn(&database, &stopped).await;
        let stopped = harness.stored(&agent.id).await;
        if segmented {
            let adoption_store = store.as_ref().clone().with_segment_adoption_enabled(true);
            history::adopt(&adoption_store, &stopped, &coordinator).await;
        }
        let stopped = harness.stored(&agent.id).await;
        assert_eq!(stopped.conversation.active_turn, Some(turn));
        let budget = OwnerStopBudgetFixture::reserve(&store, &stopped, turn).await;
        (stopped, turn, Some(budget))
    } else {
        (stopped, live_turn.unwrap(), None)
    };
    assert_format(&store, &agent.id, segmented).await;
    assert_eq!(
        stopped.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(stopped.worktree_id, ready.worktree_id);
    runtime_boundary.assert_stopped(&harness.runtime, &sandbox, &stopped);
    let restart = AgentRestartService::new(
        store.clone(),
        Arc::new(RestartObservation {
            store: store.clone(),
        }),
    );
    let agents = database.collection::<Document>("agents");
    let target =
        doc! {"_id": agent.id.as_str(), "revision": i64::try_from(stopped.revision).unwrap()};
    let row = agents
        .find_one_and_update(
            target.clone(),
            doc! {"$unset": {"owner_stop_acknowledgement": ""}},
        )
        .await
        .unwrap()
        .unwrap();
    let acknowledgement = row.get_document("owner_stop_acknowledgement").unwrap();
    assert!(store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .is_none());
    let key = "stop-restart-fixture";
    let missing = if stopped.conversation.active_turn.is_some()
        || stopped.owner_restart_first_message_turn().is_some()
    {
        AgentServiceError::RestartTurnUnsettled
    } else {
        AgentServiceError::ControlConflict
    };
    let mut unrelated = acknowledgement.clone();
    unrelated
        .get_document_mut("stop")
        .unwrap()
        .insert("operation_id", "unrelated-stop");
    restart_supported.store(true, Ordering::SeqCst);
    let conflict = AgentServiceError::ControlConflict;
    for (index, (refusal, next_fields)) in [
        (missing, doc! {"owner_stop_acknowledgement": unrelated}),
        (
            conflict.clone(),
            doc! {"owner_stop_acknowledgement": acknowledgement.clone(), "op_lease.phase": "fencing_rollback"},
        ),
        (conflict, doc! {"op_lease.phase": "executing"}),
    ].into_iter().enumerate() {
        if index != 0 {
            assert!(matches!(
                store.read_owner_stop_acknowledgement(&stopped).await,
                Err(layer2_core::sandbox::store::SandboxStoreError::Conflict)
            ));
        }
        let before = agents.find_one(target.clone()).await.unwrap().unwrap();
        assert_eq!(restart.restart(&caller, &agent.id, key).await, Err(refusal));
        runtime_boundary.assert_restart_not_dispatched();
        assert_eq!(agents.find_one(target.clone()).await.unwrap(), Some(before));
        assert_eq!(harness.stored(&agent.id).await, stopped);
        if let Some(budget) = &budget {
            budget.assert_held(&store).await;
        }
        let updated = agents
            .update_one(target.clone(), doc! {"$set": next_fields})
            .await
            .unwrap();
        assert_eq!(updated.modified_count, 1);
    }
    let restored = store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restored.stop.agent_id, stopped.id);
    assert_eq!(restored.worktree_id, stopped.worktree_id);
    assert_eq!(
        Some(restored.conversation_id),
        stopped.conversation.conversation_id
    );
    if let Some(budget) = budget {
        let acceptance = restart.restart(&caller, &agent.id, key).await.unwrap();
        if !segmented {
            let row = database
                .collection::<Document>("agents")
                .find_one(doc! {"_id": agent.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            let expected = i64::try_from(stopped.conversation.last_seq + 1).unwrap();
            let conversation = row
                .get_document("record")
                .unwrap()
                .get_document("conversation")
                .unwrap();
            assert_eq!(row.get_i64("last_seq").unwrap(), expected);
            assert_eq!(conversation.get_i64("last_seq").unwrap(), expected);
        }
        let starting = harness.stored(&agent.id).await;
        assert_eq!(starting.status, AgentStatus::Restarting);
        let row = agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
            mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
                .unwrap();
        assert_eq!(
            lease.op_kind,
            layer2_core::sandbox::lifecycle::MajorOpKind::RestartAgent
        );
        assert_eq!(lease.op_id, acceptance.operation_id);
        assert_eq!(starting.conversation.active_turn, None);
        assert_eq!(
            starting.conversation.last_seq,
            stopped.conversation.last_seq + 1
        );
        assert_eq!(
            starting.conversation.conversation_id,
            stopped.conversation.conversation_id
        );
        assert_eq!(starting.worktree_id, stopped.worktree_id);
        assert_eq!(starting.sandbox_id, stopped.sandbox_id);
        budget.assert_settled_once(&store).await;
        assert_eq!(
            restart.restart(&caller, &agent.id, key).await.unwrap(),
            acceptance
        );
        harness.run(&agent.id, SystemTime::now()).await;
        let restarted = harness.stored(&agent.id).await;
        assert_eq!(restarted.status, AgentStatus::Ready);
        assert!(restarted.work.is_settled());
        assert_eq!(restarted.id, stopped.id);
        assert_eq!(restarted.worktree_id, stopped.worktree_id);
        assert_eq!(
            restarted.conversation.conversation_id,
            stopped.conversation.conversation_id
        );
        let successor_keys = lease.effect_keys(agent.id.as_str());
        assert!(tool_records
            .find_one(doc! {
                "_id": original_tool.get("_id").unwrap().clone(),
                "record.request.operation_id": successor_keys.supervisor_operation_key("restart_agent").as_str(),
                "record.conversation": restarted.conversation.conversation_id.as_deref().unwrap(),
            })
            .await
            .unwrap()
            .is_some());
        let retained = store
            .get_sandbox(&restarted.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.lifecycle.home, sandbox.lifecycle.home);
        assert_eq!(retained.runtime, sandbox.runtime);
        assert_eq!(
            restart.restart(&caller, &agent.id, key).await.unwrap(),
            acceptance
        );
        budget.assert_settled_once(&store).await;
    } else {
        let acceptance = restart.restart(&caller, &agent.id, key).await.unwrap();
        assert_eq!(
            restart.restart(&caller, &agent.id, key).await.unwrap(),
            acceptance
        );
        let parent_before_restart = store
            .get_sandbox(&stopped.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        harness.run(&agent.id, SystemTime::now()).await;
        let ready = harness.stored(&agent.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        assert!(ready.work.is_settled());
        assert_eq!(ready.id, stopped.id);
        assert_eq!(ready.worktree_id, stopped.worktree_id);
        assert_eq!(
            ready.conversation.conversation_id,
            stopped.conversation.conversation_id
        );
        assert_eq!(
            ready.conversation.last_seq,
            stopped.conversation.last_seq + 2
        );
        runtime_boundary.wait_for_restart_replay().await;
        let checkpoint = store
            .agent_message_checkpoint(&agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(checkpoint.runtime_generation, 2);
        assert_eq!(checkpoint.output.unwrap().cursor, 4);
        assert_eq!(
            restart.restart(&caller, &agent.id, key).await.unwrap(),
            acceptance
        );
        assert_eq!(ready.sandbox_id, stopped.sandbox_id);
        let retained = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
        assert_eq!(retained.lifecycle.home, sandbox.lifecycle.home);
        assert_eq!(retained.runtime, sandbox.runtime);
        if touch_sandbox {
            assert_eq!(retained.revision, parent_before_restart.revision + 1);
            assert!(retained.last_activity_at > parent_before_restart.last_activity_at);
        }
        let authority = coordinator.local(&agent.id).await.unwrap();
        authority
            .run(operations.send_message(
                &caller,
                &agent.id,
                "Continue the same conversation".into(),
            ))
            .await
            .unwrap()
            .unwrap();
        let continued = harness.stored(&agent.id).await;
        assert_eq!(continued.status, AgentStatus::Working);
        assert_eq!(
            continued.conversation.conversation_id,
            ready.conversation.conversation_id
        );
    }
    let history = store.agent_log(&agent.id, 0, 50).await.unwrap();
    assert_eq!(history.iter().filter(|row| matches!(
        row.kind, AgentLogKind::TurnInterrupted { turn_sequence, .. } if turn_sequence == turn
    )).count(), 1);
    runtime_boundary.assert_stopped(&harness.runtime, &sandbox, &stopped);
    runtime_boundary.assert_restarted(&harness.runtime, &sandbox, &stopped, &worktree.path);
    if pin_restart_settings {
        let restarts = runtime_boundary.restarted_sessions.lock().unwrap();
        let [restart] = restarts.as_slice() else {
            panic!("expected one Restart attachment");
        };
        let expected_permission = match ready.profile.content.permission_level {
            layer2_core::profiles::PermissionLevel::Guarded => {
                layer3_adapter::PermissionLevel::Autonomous
            }
            layer2_core::profiles::PermissionLevel::Autonomous => {
                layer3_adapter::PermissionLevel::Guarded
            }
        };
        assert_eq!(restart.attached_permission, Some(expected_permission));
        let observed = restart.resent_settings.lock().unwrap();
        assert!(
            matches!(
                observed.as_slice(),
                [ConversationInput::Configure {
                    model,
                    reasoning_effort: layer3_adapter::ReasoningEffort::XHigh,
                    permission,
                    system_prompt: Some(instructions),
                }] if model == "fixture-restart-model"
                    && *permission == expected_permission
                    && instructions == "Keep the existing instructions."
            ),
            "Restart must resend the full settings after attachment, received {observed:?}"
        );
    }
    scheduler::finish_serving(maintenance).await;
    database.drop().await.unwrap();
}
