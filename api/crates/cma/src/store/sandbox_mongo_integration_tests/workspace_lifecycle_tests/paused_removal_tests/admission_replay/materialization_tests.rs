use super::*;
use layer2_core::AgentId;
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, MutationProvenance, OpenAgentCompletePayload,
    RuntimeIdentity, WorktreeTarget,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_guarded_pause_executing_materialization() {
    Box::pin(verify_materialization(OpExecPhase::Executing)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_guarded_pause_rollback_materialization() {
    Box::pin(verify_materialization(OpExecPhase::FencingRollback)).await;
}

async fn verify_materialization(phase: OpExecPhase) {
    for timing in [
        Timing::Live,
        Timing::HolderExpired,
        Timing::DeadlineElapsed,
        Timing::BothElapsed,
    ] {
        let (client, name) = database("guarded_pause_materialization").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let at = layer2_core::now_rfc3339();
        let parent = MongoSandboxStore::retained_pause_fixture_sandbox();
        let workspace = ready_workspace(&parent, "wks_atomic", "project");
        store.create_sandbox(parent.clone()).await.unwrap();
        store.create_workspace(workspace.clone()).await.unwrap();
        let (sibling, ready_tree, ready_pin) =
            seed_child(&store, &parent, &workspace, 1, WorktreeStatus::Ready, &at).await;
        let (target, removed_tree, original_pin) =
            seed_child(&store, &parent, &workspace, 2, WorktreeStatus::Removed, &at).await;
        let target_filter = doc! {"_id": target.as_str()};

        let replay = || store.begin_workspace_removal(&workspace.id, &workspace.owner, at.clone());
        let removing = replay().await.unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
        let workspace_filter = doc! {"_id": workspace.id.as_str()};
        let admitted = row(&store.workspaces, workspace.id.as_str()).await;
        assert_eq!(
            admitted.get_document("workspace_removal_victims").unwrap(),
            &doc! {"agents": [sibling.as_str(), target.as_str()], "worktrees": [ready_tree.id.as_str(), removed_tree.id.as_str()]}
        );
        let mut lease: ActiveOpLease =
            mongodb::bson::deserialize_from_bson(admitted.get("op_lease").unwrap().clone())
                .unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::RemoveWorkspace);
        lease.phase = phase;
        timing.apply(
            &mut lease,
            mongodb::bson::DateTime::parse_rfc3339_str(&at)
                .unwrap()
                .timestamp_millis(),
        );
        let mut custody = doc! {"op_lease": mongodb::bson::serialize_to_document(&lease).unwrap()};
        if phase == OpExecPhase::FencingRollback {
            let pin =
                crate::store::workspace_admission::commit::effect_runtime_target(&lease, &parent)
                    .unwrap();
            custody.insert("workspace_effect_target", pin);
        }
        assert_eq!(
            store
                .workspaces
                .update_one(workspace_filter, doc! {"$set": custody})
                .await
                .unwrap()
                .matched_count,
            1
        );
        let paused = guarded_pause(&client, &store, &parent, &at).await;
        let removing = store.get_workspace(&workspace.id).await.unwrap().unwrap();
        let read_snapshot = || {
            snapshot(
                &store,
                &paused,
                &workspace,
                [&sibling, &target],
                [&ready_tree, &removed_tree],
            )
        };

        let assert_refusal = || async {
            let before = read_snapshot().await;
            let outcome = if phase == OpExecPhase::Executing {
                Err(SandboxStoreError::Conflict)
            } else {
                Ok(removing.clone())
            };
            assert_eq!(replay().await, outcome, "{phase:?} {timing:?}");
            assert_eq!(read_snapshot().await, before);
        };

        let mut wrong_checkout = original_pin.clone();
        wrong_checkout.resources.worktree.name = "wt-99".into();
        for pin in [None, Some(&ready_pin), Some(&wrong_checkout)] {
            let update = match pin {
                Some(pin) => {
                    doc! {"$set": {"startup_open_payload": mongodb::bson::serialize_to_document(pin).unwrap()}}
                }
                None => doc! {"$unset": {"startup_open_payload": ""}},
            };
            assert_eq!(
                store
                    .agents
                    .update_one(target_filter.clone(), update)
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
            assert_refusal().await;
        }
        let original_provenance = row(&store.agents, target.as_str())
            .await
            .get_document("startup_open_provenance")
            .unwrap()
            .clone();
        let mut foreign_home: MutationProvenance =
            mongodb::bson::deserialize_from_document(original_provenance.clone()).unwrap();
        foreign_home.runtime.home_identity = "fixture-foreign-home".into();
        assert_eq!(
            store.agents.update_one(
                target_filter.clone(),
                doc! {"$set": {
                    "startup_open_payload": mongodb::bson::serialize_to_document(&original_pin).unwrap(),
                    "startup_open_provenance": mongodb::bson::serialize_to_document(&foreign_home).unwrap(),
                }},
            ).await.unwrap().matched_count,
            1
        );
        assert_refusal().await;
        assert_eq!(
            store
                .agents
                .update_one(
                    target_filter.clone(),
                    doc! {"$set": {"startup_open_provenance": original_provenance}},
                )
                .await
                .unwrap()
                .matched_count,
            1
        );

        let set_branch = async |branch: &str| {
            assert_eq!(
                store
                    .worktrees
                    .update_one(
                        doc! {"_id": removed_tree.id.as_str()},
                        doc! {"$set": {"record.branch": branch}},
                    )
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
        };
        set_branch("cma/unrelated-checkout").await;
        assert_refusal().await;
        let mut forged_pin = original_pin.clone();
        forged_pin.rt_op_id = "f".repeat(64);
        assert_ne!(forged_pin.rt_op_id, original_pin.rt_op_id);
        let set_pin = async |pin: &OpenAgentCompletePayload| {
            assert_eq!(
                store.agents.update_one(
                    target_filter.clone(),
                    doc! {"$set": {
                        "startup_open_payload": mongodb::bson::serialize_to_document(pin).unwrap(),
                    }},
                ).await.unwrap().matched_count,
                1
            );
        };
        set_branch(&format!("cma/{}", removed_tree.name)).await;
        set_pin(&forged_pin).await;
        assert_refusal().await;
        set_pin(&original_pin).await;
        set_branch(&removed_tree.branch).await;
        let before = read_snapshot().await;
        assert!(!before.parent.contains_key("pending_dir_tombstones"));
        if phase == OpExecPhase::FencingRollback {
            assert_eq!(replay().await, Ok(removing));
            assert_eq!(read_snapshot().await, before);
        } else {
            let removed = replay().await.unwrap();
            assert_eq!(removed.status, WorkspaceStatus::Removed);
            assert_eq!(removed.revision, removing.revision + 1);
            let after = read_snapshot().await;
            assert_one_removal(&before, &after, &workspace, &ready_tree, &ready_pin);
            let tombstones = after.parent.get_array("pending_dir_tombstones").unwrap();
            assert!(tombstones.iter().all(|entry| {
                entry.as_document().unwrap().get_str("path").unwrap() != removed_tree.path
            }));
            let slot_path = format!("/home/cma/.cma/agents/{target}/home");
            assert_eq!(
                tombstones
                    .iter()
                    .filter_map(|entry| entry.as_document())
                    .filter(|entry| {
                        entry.get_str("incarnation_id").ok() == Some(target.as_str())
                            && entry.get_str("path").ok() == Some(slot_path.as_str())
                    })
                    .count(),
                1
            );
            assert_eq!(after.trees[1], before.trees[1]);
            assert_eq!(replay().await, Ok(removed));
            assert_eq!(read_snapshot().await, after);
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[derive(Debug, PartialEq)]
struct Snapshot {
    workspace: Document,
    parent: Document,
    agents: [Document; 2],
    trees: [Option<Worktree>; 2],
    logs: [Vec<AgentLogEntry>; 2],
    events: Vec<SandboxEvent>,
}

async fn row(collection: &mongodb::Collection<Document>, id: &str) -> Document {
    collection
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap()
}

async fn snapshot(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    workspace: &Workspace,
    [sibling, target]: [&AgentId; 2],
    [ready_tree, removed_tree]: [&Worktree; 2],
) -> Snapshot {
    Snapshot {
        workspace: row(&store.workspaces, workspace.id.as_str()).await,
        parent: row(&store.sandboxes, parent.id.as_str()).await,
        agents: [
            row(&store.agents, sibling.as_str()).await,
            row(&store.agents, target.as_str()).await,
        ],
        trees: [
            store.get_worktree(&ready_tree.id).await.unwrap(),
            store.get_worktree(&removed_tree.id).await.unwrap(),
        ],
        logs: [
            store.agent_log(sibling, 0, 20).await.unwrap(),
            store.agent_log(target, 0, 20).await.unwrap(),
        ],
        events: store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
    }
}

fn assert_one_removal(
    before: &Snapshot,
    after: &Snapshot,
    workspace: &Workspace,
    ready_tree: &Worktree,
    ready_pin: &OpenAgentCompletePayload,
) {
    assert!(after.events.starts_with(&before.events));
    assert_eq!(after.events.iter().filter(|event| matches!(
        &event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &workspace.id
    )).count(), 1);
    let tombstones = after.parent.get_array("pending_dir_tombstones").unwrap();
    assert_eq!(
        tombstones
            .iter()
            .filter_map(|entry| entry.as_document())
            .filter(|entry| {
                entry.get_str("incarnation_id").ok() == Some(ready_pin.rt_op_id.as_str())
                    && entry.get_str("path").ok() == Some(ready_tree.path.as_str())
            })
            .count(),
        1
    );
    for index in 0..2 {
        assert_eq!(after.agents[index].get_str("status").unwrap(), "deleted");
        assert_eq!(
            after.trees[index].as_ref().unwrap().status,
            WorktreeStatus::Removed
        );
        let logs = &after.logs[index];
        assert!(logs.starts_with(&before.logs[index]));
        assert_eq!(logs.len(), before.logs[index].len() + 1);
        assert_eq!(logs.last().unwrap().kind, AgentLogKind::Deleted);
        assert_eq!(
            logs.last().unwrap().seq,
            before.logs[index].last().unwrap().seq + 1
        );
    }
}

async fn seed_child(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    workspace: &Workspace,
    number: u64,
    status: WorktreeStatus,
    at: &str,
) -> (AgentId, Worktree, OpenAgentCompletePayload) {
    let (mut tree, mut agent) = worktree_and_agent(&parent.id);
    agent.id = AgentId(format!("agt_replay_{number}"));
    agent.creation_key = format!("materialization-{number}");
    tree.id = WorktreeId(format!("wkt_replay_{number}"));
    tree.agent_id = Some(agent.id.clone());
    tree.name = format!("wt-{number}");
    tree.path = format!("{}/.worktrees/{}", workspace.path, tree.name);
    tree.base_commit = workspace.resolved_commit.clone().unwrap();
    tree.status = status;
    agent.worktree_id = tree.id.clone();
    let operation = crate::store::agents::startup_operation_id(
        &agent.origin,
        &agent.owner,
        &agent.creation_key,
    );
    let key = layer2_core::DeterministicKeyTree::new(agent.id.as_str(), operation, 1)
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    tree.branch = format!("cma/{}-{key}", tree.name);
    let payload = OpenAgentCompletePayload {
        rt_op_id: key,
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(agent.id.to_string()),
            worktree: WorktreeTarget {
                workspace: workspace.name.clone(),
                name: tree.name.clone(),
            },
            base: tree.base_commit.clone(),
            files: Vec::new(),
            symlinks: Vec::new(),
            skills: Vec::new(),
        },
        launch: AgentProcessPlan {
            program: "fixture-agent".into(),
            args: Vec::new(),
            env: Default::default(),
        },
    };
    let runtime = parent.runtime.as_ref().unwrap();
    let provenance = MutationProvenance {
        originating_fence: 1,
        runtime: RuntimeIdentity {
            sandbox_id: parent.id.to_string(),
            generation: runtime.provision_generation.unwrap(),
            home_identity: parent
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            boot_id: runtime.boot_id.clone().unwrap(),
        },
        workspace_id: Some(workspace.id.to_string()),
    };
    store.create_worktree(tree.clone()).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    let created_revision = agent.revision;
    agent.conversation.conversation_id = Some(format!("retained-conversation-{number}"));
    agent.conversation.runtime_generation = Some(1);
    agent.ready_at = Some(at.into());
    agent
        .transition(
            AgentStatus::Stopped,
            at.into(),
            Some(layer2_core::sandbox::AgentStopReason::Owner),
        )
        .unwrap();
    store
        .save_agent(created_revision, agent.clone())
        .await
        .unwrap();
    assert_eq!(store.agents.update_one(
        doc! {"_id": agent.id.as_str()},
        doc! {"$set": {
            "startup_open_payload": mongodb::bson::serialize_to_document(&payload).unwrap(),
            "startup_open_provenance": mongodb::bson::serialize_to_document(&provenance).unwrap(),
        }},
    ).await.unwrap().matched_count, 1);
    store
        .append_agent_log(
            &agent.id,
            at.into(),
            AgentLogKind::Created {
                workspace_id: workspace.id.clone(),
                worktree_id: tree.id.clone(),
            },
        )
        .await
        .unwrap();
    store
        .append_agent_log(
            &agent.id,
            at.into(),
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            },
        )
        .await
        .unwrap();
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    let logs = store.agent_log(&agent.id, 0, 20).await.unwrap();
    assert_eq!(current.conversation.last_seq, 2);
    assert_eq!(logs.len(), 2);
    (agent.id, tree, payload)
}
