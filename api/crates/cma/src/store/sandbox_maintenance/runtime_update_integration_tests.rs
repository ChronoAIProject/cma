use super::*;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo_integration_tests::work_lease_deadline;
use crate::store::sandbox_transactions::{
    atomic_update::ActiveImageUpdate, ApplyError as UpdateError,
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AgentWorkerStore, WorkspaceWorkerStore};

#[path = "pause_receiver_epoch_tests.rs"]
mod pause_receiver_epoch;
#[path = "runtime_update_receiver_epoch_tests.rs"]
mod receiver_epoch;

const UPDATE_IMAGE: &str = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

pub(super) fn workspace(sandbox: &Sandbox) -> Workspace {
    Workspace {
        id: WorkspaceId(format!("wks_{}", sandbox.id)),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_runtime_update".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "update".into(),
                },
                name: "update".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "update".into(),
        path: "/home/cma/update".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(IDLE_AT.into()),
        next_worktree_number: 2,
        created_at: IDLE_AT.into(),
        ready_at: Some(IDLE_AT.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

fn admit_deletion(agent: &mut Agent) {
    let now = i64::try_from(layer2_core::seconds_from_rfc3339(IDLE_AT).unwrap()).unwrap() * 1_000;
    agent.status = AgentStatus::Deleting;
    agent.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "delete-fixture".into(),
        MajorOpKind::DeleteAgent,
        "fixture-worker".into(),
        now,
    ));
}

/// Store the Agent's admitted operation lease where the store keeps it: the
/// row's top-level op_lease. The Agent record itself never serializes it.
async fn store_operation_lease(store: &MongoSandboxStore, agent: &Agent) {
    let Some(lease) = agent.operation_lease() else {
        return;
    };
    let lease = crate::store::sandbox_mongo::record_bson(lease).unwrap();
    let stored = store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {"op_lease": lease}},
        )
        .await
        .unwrap();
    assert_eq!(stored.matched_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_update_mongo_defers_work_and_fences_all_children_when_idle() {
    for scenario in [
        "turn",
        "cleanup",
        "workspace",
        "workspace_lease",
        "unreadable_ceilings",
        "idle",
    ] {
        let (client, name, store) = database().await;
        let sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
        store.create_sandbox(sandbox.clone()).await.unwrap();
        let mut agent = ready_agent(&sandbox, &format!("agt_{scenario}"));
        let mut workspace = workspace(&sandbox);
        match scenario {
            "turn" => {
                agent.status = AgentStatus::Working;
                agent.conversation.active_turn = Some(2);
            }
            "cleanup" => {
                admit_deletion(&mut agent);
            }
            "workspace" | "workspace_lease" => {
                workspace.status = WorkspaceStatus::Removing;
                workspace.work = WorkspaceWorkState::new(IDLE_AT.into());
                if scenario == "workspace_lease" {
                    workspace
                        .claim_work("removing".into(), IDLE_AT, LATER.into())
                        .unwrap();
                }
            }
            _ => {
                agent.status = AgentStatus::Stopped;
            }
        }
        insert_agent(&store, &agent, IDLE_AT).await;
        store_operation_lease(&store, &agent).await;
        store.create_workspace(workspace.clone()).await.unwrap();
        if scenario == "unreadable_ceilings" {
            store.budget_settings.insert_one(doc! {
                "_id": "platform",
                "document_schema_version": crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
                "settings": mongodb::bson::serialize_to_bson(&store.initial_settings.platform()).unwrap(),
                "admission_ceilings": "malformed ceilings",
            }).await.unwrap();
        }
        let now_ms = store
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap();
        let at = rfc3339_at(
            std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_millis(now_ms.try_into().unwrap()),
        );
        let mut session = client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        let result = store
            .stage_active_image_update_with_agents(
                scope,
                &sandbox,
                ActiveImageUpdate {
                    request_id: scenario,
                    operation_id: scenario,
                    target_image: UPDATE_IMAGE,
                    owner_member: "fixture-member",
                    owner_epoch: 1,
                    admitted_at_ms: now_ms,
                    at: &at,
                },
            )
            .await;
        if scenario == "idle" {
            let (session, rotating, lease, target) = result.unwrap();
            session.commit_transaction().await.unwrap();
            assert_eq!(rotating.status, SandboxStatus::Rotating);
            assert_eq!(lease.op_kind, MajorOpKind::UpdateSandboxImage);
            assert_eq!(rotating.in_flight_operation(), Some(&lease));
            assert_eq!(target.target_image, UPDATE_IMAGE);
            assert_eq!(Some(&target.original), sandbox.runtime.as_ref());
            assert_eq!(
                store.get_sandbox(&sandbox.id).await.unwrap(),
                Some(rotating)
            );
        } else {
            let expected = if scenario == "unreadable_ceilings" {
                SandboxStoreError::Budget(layer2_core::budget::BudgetError::Unavailable)
            } else {
                SandboxStoreError::Conflict
            };
            assert!(matches!(result, Err(UpdateError::Domain(error)) if error == expected));
            session.abort_transaction().await.unwrap();
        }
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            store.get_workspace(&workspace.id).await.unwrap(),
            Some(workspace.clone())
        );
        if scenario == "idle" {
            for (collection, id) in [
                (&store.agents, agent.id.as_str()),
                (&store.workspaces, workspace.id.as_str()),
            ] {
                let row = collection
                    .find_one(doc! {"_id": id})
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(row.get_i64("sandbox_maintenance_fence").unwrap(), 1);
            }
            // A stale new writer cannot acquire runtime authority after admission.
            let mut pending = agent.clone();
            admit_deletion(&mut pending);
            store
                .agents
                .replace_one(
                    doc! {"_id": agent.id.as_str()},
                    agent_document(&pending).unwrap(),
                )
                .await
                .unwrap();
            store_operation_lease(&store, &pending).await;
            assert!(store
                .claim_agent_work(
                    &agent.id,
                    "late",
                    LATER.into(),
                    "2026-09-05T00:40:00Z".into()
                )
                .await
                .unwrap()
                .is_none());
            let mut pending_workspace = workspace.clone();
            pending_workspace.status = WorkspaceStatus::Removing;
            pending_workspace.work = WorkspaceWorkState::new(IDLE_AT.into());
            store
                .workspaces
                .replace_one(
                    doc! {"_id": workspace.id.as_str()},
                    crate::store::workspaces::workspace_document(&pending_workspace).unwrap(),
                )
                .await
                .unwrap();
            assert!(store
                .claim_workspace_work(&workspace.id, "late", LATER.into(), work_lease_deadline())
                .await
                .unwrap()
                .is_none());
        } else {
            assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_update_mongo_fence_conflicts_with_a_turn_after_idle_snapshot() {
    let (client, name, store) = database().await;
    let sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(sandbox.clone()).await.unwrap();
    let ready = ready_agent(&sandbox, "agt_update_turn_race");
    insert_agent(&store, &ready, IDLE_AT).await;
    let now_ms = store
        .sandbox_phases("active")
        .server_time_ms()
        .await
        .unwrap();
    let at = rfc3339_at(
        std::time::SystemTime::UNIX_EPOCH
            + std::time::Duration::from_millis(now_ms.try_into().unwrap()),
    );
    let request = || ActiveImageUpdate {
        request_id: "update-race",
        operation_id: "update-race-operation",
        target_image: UPDATE_IMAGE,
        owner_member: "fixture-member",
        owner_epoch: 1,
        admitted_at_ms: now_ms,
        at: &at,
    };
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    evidence::live_activities(&store, std::slice::from_ref(&ready), &mut session, &at)
        .await
        .unwrap();
    let mut working = ready.clone();
    working
        .transition(AgentStatus::Working, LATER.into(), None)
        .unwrap();
    working.conversation.active_turn = Some(2);
    working.conversation.last_seq = 3;
    store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(layer2_core::sandbox::store::SandboxMutationGuard::capture(
                &sandbox,
            )),
            expected_agent_revision: ready.revision,
            expected_last_seq: ready.conversation.last_seq,
            runtime_generation: 1,
            agent: working.clone(),
            appended_at: LATER.into(),
            agent_logs: vec![
                AgentLogKind::TurnStarted {
                    model: None,
                    turn_sequence: 2,
                    origin_key: None,
                },
                AgentLogKind::OwnerMessage {
                    content: "Continue work.".into(),
                },
            ],
        })
        .await
        .unwrap();
    let result = store
        .stage_active_image_update(&mut session, &sandbox, request(), None)
        .await;
    assert!(matches!(result, Err(UpdateError::Driver(error)) if is_transient(&error)));
    session.abort_transaction().await.unwrap();

    let scope = TransactionScope::start(&mut session).await.unwrap();
    let refused = store
        .stage_active_image_update_with_agents(scope, &sandbox, request())
        .await;
    assert!(matches!(
        refused,
        Err(UpdateError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
    assert_eq!(store.get_agent(&ready.id).await.unwrap(), Some(working));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_update_mongo_preserves_deleted_turn_output_and_removed_worktree() {
    use crate::store::sandbox_mongo::record_bson;
    use layer2_core::sandbox::store::{AgentMessageCheckpoint, WorktreeStore};
    use layer2_core::sandbox::{
        AgentMessageAssembly, AgentOperationIntent, AgentOperationRecord, AgentStopReason,
        AgentUpdateOutcome, Worktree, WorktreeStatus,
    };

    let (client, name, store) = database().await;
    let sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(sandbox.clone()).await.unwrap();
    let mut deleted = ready_agent(&sandbox, "agt_deleted_history");
    deleted.conversation.active_turn = Some(98);
    deleted.conversation.last_seq = 120;
    let mut operation = AgentOperationRecord::new(
        97,
        1,
        98,
        AgentOperationIntent::send_message("historical request"),
        IDLE_AT.into(),
    )
    .unwrap();
    operation.mark_execution_observed(IDLE_AT.into()).unwrap();
    deleted.conversation.operation = Some(operation);
    deleted
        .transition(
            AgentStatus::Stopped,
            IDLE_AT.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    deleted
        .transition(AgentStatus::Deleted, IDLE_AT.into(), None)
        .unwrap();
    deleted.validate_conversation().unwrap();
    insert_agent(&store, &deleted, IDLE_AT).await;
    let logs = (2..=120)
        .map(|seq| {
            log_document(&AgentLogEntry {
                agent_id: deleted.id.clone(),
                seq,
                appended_at: IDLE_AT.into(),
                kind: if seq == 120 {
                    AgentLogKind::Deleted
                } else {
                    AgentLogKind::AgentMessage {
                        content: "historical output".into(),
                    }
                },
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    store.agent_log.insert_many(logs).await.unwrap();
    let workspace = workspace(&sandbox);
    store.create_workspace(workspace.clone()).await.unwrap();
    let worktree = Worktree {
        id: deleted.worktree_id.clone(),
        workspace_id: deleted.workspace_id.clone(),
        sandbox_id: deleted.sandbox_id.clone(),
        owner: deleted.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/update/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: Some(deleted.id.clone()),
        revision: 1,
    };
    store.create_worktree(worktree.clone()).await.unwrap();
    let mut assembly = serde_json::to_value(AgentMessageAssembly::default()).unwrap();
    assembly["content"] = serde_json::json!("x".repeat(66));
    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: uuid::Uuid::new_v4().to_string(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: deleted.conversation.conversation_id.clone().unwrap(),
        runtime_generation: 1,
        active_turn: Some(98),
        after_seq: 120,
        assembly: serde_json::from_value(assembly).unwrap(),
        outcome: AgentUpdateOutcome {
            appended: vec![],
            turn_closed: false,
        },
        output: Some(layer3_adapter::RuntimeOutputSource {
            native_conversation_id: deleted.conversation.conversation_id.clone().unwrap(),
            stream_id: uuid::Uuid::new_v4().to_string(),
            cursor: 673,
            payload_sha256: "b".repeat(64),
        }),
    };
    checkpoint.validate().unwrap();
    store
        .agents
        .update_one(
            doc! { "_id": deleted.id.as_str() },
            doc! {
                "$set": { "agent_message_checkpoint": record_bson(&checkpoint).unwrap() }
            },
        )
        .await
        .unwrap();
    let before = store
        .agents
        .find_one(doc! { "_id": deleted.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    let history = store.agent_log(&deleted.id, 0, 200).await.unwrap();
    let now_ms = store
        .sandbox_phases("active")
        .server_time_ms()
        .await
        .unwrap();
    let at = rfc3339_at(
        std::time::SystemTime::UNIX_EPOCH
            + std::time::Duration::from_millis(now_ms.try_into().unwrap()),
    );
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let (session, next, lease, target) = store
        .stage_active_image_update_with_agents(
            scope,
            &sandbox,
            ActiveImageUpdate {
                request_id: "update-deleted-history",
                operation_id: "update-deleted-history-operation",
                target_image: UPDATE_IMAGE,
                owner_member: "fixture-member",
                owner_epoch: 1,
                admitted_at_ms: now_ms,
                at: &at,
            },
        )
        .await
        .unwrap_or_else(|error| match error {
            UpdateError::Domain(error) => panic!("{error}"),
            UpdateError::Driver(error) => panic!("{error}"),
        });
    assert!(matches!(
        crate::store::sandbox_mongo::commit_transaction(session).await,
        crate::store::sandbox_mongo::CommitOutcome::Committed
    ));
    assert_eq!(next.status, SandboxStatus::Rotating);
    assert_eq!(next.in_flight_operation(), Some(&lease));
    assert_eq!(lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(target.target_image, UPDATE_IMAGE);
    assert_eq!(Some(&target.original), sandbox.runtime.as_ref());
    let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
    let operation = store
        .read_admitted_sandbox_operation(&sandbox.id, shard)
        .await
        .unwrap()
        .expect("the image update lease was committed");
    assert_eq!(operation.lease, lease);
    let participants = store
        .read_image_update_participants(&operation)
        .await
        .unwrap()
        .expect("the image update still owns its participant snapshot");
    assert!(
        participants.slots.is_empty(),
        "a Deleted Agent cannot be reopened"
    );
    let mut after = store
        .agents
        .find_one(doc! { "_id": deleted.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.remove("sandbox_maintenance_fence"),
        Some(1_i64.into())
    );
    assert_eq!(
        mongodb::bson::serialize_to_vec(&after).unwrap(),
        mongodb::bson::serialize_to_vec(&before).unwrap(),
        "Agent record and private output sidecar must be byte-for-byte unchanged"
    );
    assert_eq!(store.agent_log(&deleted.id, 0, 200).await.unwrap(), history);
    assert_eq!(store.get_agent(&deleted.id).await.unwrap(), Some(deleted));
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    assert_eq!(
        store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree)
    );
    client.database(&name).drop().await.unwrap();
}
