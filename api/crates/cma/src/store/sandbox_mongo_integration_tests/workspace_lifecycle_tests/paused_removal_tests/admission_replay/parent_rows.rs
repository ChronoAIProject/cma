use super::*;
use mongodb::Collection;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_nonoffline_and_absent_parent() {
    let (client, name) = database("workspace_nonoffline_admission_replay").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_replay_nonoffline");
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(&parent, "wks_atomic", "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let workspace_filter = doc! {"_id": workspace.id.as_str()};
    let parent_filter = doc! {"_id": parent.id.as_str()};
    let corrupt = doc! {"_id": "agt_corrupt", "workspace_id": workspace.id.as_str()};
    store.agents.insert_one(corrupt.clone()).await.unwrap();
    let foreign = layer2_core::SubjectId("foreign-owner".into());
    for status in [
        Some(SandboxStatus::Active),
        Some(SandboxStatus::Failed),
        Some(SandboxStatus::Provisioning),
        Some(SandboxStatus::Pausing),
        Some(SandboxStatus::Reviving),
        Some(SandboxStatus::Rotating),
        Some(SandboxStatus::Retiring),
        None,
    ] {
        if let Some(status) = status {
            write_row(
                &store.sandboxes,
                &parent_filter,
                doc! {"$set": {"status": status.as_str()}},
            )
            .await;
        } else {
            store
                .sandboxes
                .delete_one(parent_filter.clone())
                .await
                .unwrap();
        }
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            write_row(
                &store.workspaces,
                &workspace_filter,
                doc! {"$set": {
                    "op_lease.phase": mongodb::bson::serialize_to_bson(&phase).unwrap(),
                }},
            )
            .await;
            let before = read_row(&store.workspaces, &workspace_filter).await;
            assert_eq!(remove().await, Ok(removing.clone()), "{status:?} {phase:?}");
            assert_eq!(
                store
                    .begin_workspace_removal(&workspace.id, &foreign, NOW.into())
                    .await,
                Err(SandboxStoreError::NotFound)
            );
            assert_eq!(read_row(&store.workspaces, &workspace_filter).await, before);
            assert_eq!(
                read_row(&store.agents, &doc! {"_id": "agt_corrupt"}).await,
                corrupt
            );
            let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
            assert!(events.is_empty());
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_retired_and_removed() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        verify_retired_victim(false, RetiredVictim::Empty, phase, Timing::Live).await;
        verify_retired_victim(true, RetiredVictim::Empty, phase, Timing::BothElapsed).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_older_admission() {
    let (client, name) = database("workspace_older_admission_replay").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = sandbox("sbx_older_workspace_removal");
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(&parent, "wks_atomic", "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let filter = doc! {"_id": workspace.id.as_str()};
    retire(&store, &mut parent, true).await;
    write_row(
        &store.workspaces,
        &filter,
        doc! {"$unset": {"op_lease": ""}},
    )
    .await;
    let original = read_row(&store.workspaces, &filter).await;
    assert_eq!(remove().await, Ok(removing));
    assert_eq!(read_row(&store.workspaces, &filter).await, original);
    write_row(
        &store.workspaces,
        &filter,
        doc! {"$unset": {"workspace_removal_victims": ""}},
    )
    .await;
    let absent_victims = read_row(&store.workspaces, &filter).await;
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
    assert_eq!(read_row(&store.workspaces, &filter).await, absent_victims);
    write_row(
        &store.workspaces,
        &filter,
        doc! {"$set": {
            "workspace_removal_victims": {"agents": "malformed", "worktrees": Bson::Array(vec![])},
        }},
    )
    .await;
    let malformed_victims = read_row(&store.workspaces, &filter).await;
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
    assert_eq!(
        read_row(&store.workspaces, &filter).await,
        malformed_victims
    );
    let invalid_operation = ActiveOpLease::successor(
        None,
        "other-create".into(),
        MajorOpKind::CreateWorkspace,
        "fixture".into(),
        1,
    )
    .unwrap();
    for lease in [
        Bson::String("malformed-lease".into()),
        mongodb::bson::serialize_to_bson(&invalid_operation).unwrap(),
    ] {
        let malformed = matches!(lease, Bson::String(_));
        write_row(
            &store.workspaces,
            &filter,
            doc! {"$set": {
                "workspace_removal_victims": original["workspace_removal_victims"].clone(),
                "op_lease": lease,
            }},
        )
        .await;
        let before = read_row(&store.workspaces, &filter).await;
        let error = remove().await.unwrap_err();
        if malformed {
            assert!(matches!(error, SandboxStoreError::Corrupt(_)), "{error}");
        } else {
            assert_eq!(error, SandboxStoreError::Conflict);
        }
        assert_eq!(read_row(&store.workspaces, &filter).await, before);
    }
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    assert!(events.is_empty());
    client.database(&name).drop().await.unwrap();
}

async fn read_row(collection: &Collection<Document>, filter: &Document) -> Document {
    collection.find_one(filter.clone()).await.unwrap().unwrap()
}

async fn write_row(collection: &Collection<Document>, filter: &Document, update: Document) {
    let result = collection.update_one(filter.clone(), update).await.unwrap();
    assert_eq!(result.matched_count, 1);
}

async fn retire(store: &MongoSandboxStore, parent: &mut Sandbox, proved: bool) {
    parent.status = SandboxStatus::Retired;
    parent.retired_at = Some(NOW.into());
    if proved {
        parent.runtime = None;
    }
    let fields = crate::store::sandboxes::sandbox_replacement_fields(parent).unwrap();
    let filter = doc! {"_id": parent.id.as_str()};
    write_row(&store.sandboxes, &filter, doc! {"$set": fields}).await;
    let stored = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(stored, *parent);
}

#[derive(Clone, Copy, Debug)]
enum RetiredVictim {
    Empty,
    Terminal,
    Eligible,
    ChildRefusal,
    Orphan,
    MissingVictim,
    UnprovedDelete,
    CorruptLineage,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_proved_retired() {
    verify_retired_victims(true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_unproved_retired() {
    verify_retired_victims(false).await;
}

async fn verify_retired_victims(proved: bool) {
    use RetiredVictim::*;
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        for (victim, timing) in [
            (Terminal, Timing::HolderExpired),
            (Eligible, Timing::DeadlineElapsed),
            (ChildRefusal, Timing::BothElapsed),
            (Orphan, Timing::Live),
            (MissingVictim, Timing::HolderExpired),
            (UnprovedDelete, Timing::DeadlineElapsed),
            (CorruptLineage, Timing::BothElapsed),
        ] {
            verify_retired_victim(proved, victim, phase, timing).await;
        }
    }
}

async fn verify_retired_victim(
    proved: bool,
    victim: RetiredVictim,
    phase: OpExecPhase,
    timing: Timing,
) {
    use RetiredVictim::*;

    let (client, name) = database("workspace_retired_victim_matrix").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = sandbox("sbx_replay_retired_victim");
    parent.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-image".into(),
        provision_generation: None,
        bound_at: NOW.into(),
    });
    let workspace = ready_workspace(&parent, "wks_atomic", "project");
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let (mut tree, mut child) = worktree_and_agent(&parent.id);
    tree.status = WorktreeStatus::Removed;
    match victim {
        Empty => {}
        Orphan => {
            tree.agent_id = None;
            tree.status = WorktreeStatus::Ready;
        }
        Eligible | ChildRefusal | CorruptLineage => {
            child.status = AgentStatus::Stopped;
            child.stopped_at = Some(NOW.into());
            child.stop_reason = Some(layer2_core::sandbox::AgentStopReason::Owner);
            if matches!(victim, Eligible) {
                child.origin = layer2_core::sandbox::AgentOrigin::Lifecycle {
                    operation_id: "retired-child-admission".into(),
                };
                assert!(child.has_no_runtime_effects());
            } else {
                child.ready_at = Some(NOW.into());
            }
        }
        _ => {
            child.status = AgentStatus::Deleted;
            child.deleted_at = Some(NOW.into());
        }
    }
    if !matches!(victim, Empty | Orphan) {
        store.create_agent(child.clone()).await.unwrap();
        store
            .append_agent_log(
                &child.id,
                NOW.into(),
                AgentLogKind::Created {
                    workspace_id: workspace.id.clone(),
                    worktree_id: tree.id.clone(),
                },
            )
            .await
            .unwrap();
        if child.status == AgentStatus::Deleted {
            store
                .append_agent_log(&child.id, NOW.into(), AgentLogKind::Deleted)
                .await
                .unwrap();
        }
    }
    if !matches!(victim, Empty) {
        store.create_worktree(tree.clone()).await.unwrap();
    }
    let mut sibling = tree.clone();
    sibling.id = WorktreeId("wkt_retired_sibling".into());
    sibling.name = "wt-2".into();
    sibling.path = format!("{}/.worktrees/wt-2", workspace.path);
    sibling.agent_id = None;
    if matches!(victim, MissingVictim) {
        store.create_worktree(sibling.clone()).await.unwrap();
    }
    let at = rfc3339_at(SystemTime::now());
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, at.clone());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let workspace_filter = doc! {"_id": workspace.id.as_str()};
    let parent_filter = doc! {"_id": parent.id.as_str()};
    let children = doc! {"workspace_id": workspace.id.as_str()};
    let admitted = read_row(&store.workspaces, &workspace_filter).await;
    let mut trees = if matches!(victim, Empty) {
        vec![]
    } else {
        vec![tree.id.as_str()]
    };
    if matches!(victim, MissingVictim) {
        trees.push(sibling.id.as_str());
    }
    trees.sort_unstable();
    let agents = if matches!(victim, Empty | Orphan) {
        vec![]
    } else {
        vec![child.id.as_str()]
    };
    assert_eq!(
        admitted.get_document("workspace_removal_victims").unwrap(),
        &doc! {"agents": agents, "worktrees": trees}
    );
    let mut lease: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(admitted["op_lease"].clone()).unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RemoveWorkspace);
    lease.phase = phase;
    let now = mongodb::bson::DateTime::parse_rfc3339_str(&at).unwrap();
    timing.apply(&mut lease, now.timestamp_millis());
    let update = doc! {"$set": {"op_lease": mongodb::bson::serialize_to_bson(&lease).unwrap()}};
    write_row(&store.workspaces, &workspace_filter, update).await;
    retire(&store, &mut parent, proved).await;

    match victim {
        MissingVictim => {
            let filter = doc! {"_id": sibling.id.as_str()};
            let deleted = store.worktrees.delete_one(filter).await.unwrap();
            assert_eq!(deleted.deleted_count, 1);
        }
        UnprovedDelete => {
            let filter = doc! {"_id": child.id.as_str()};
            write_row(
                &store.agents,
                &filter,
                doc! {"$unset": {"record.deleted_at": ""}},
            )
            .await;
        }
        CorruptLineage => {
            let filter = doc! {"_id": tree.id.as_str()};
            write_row(
                &store.worktrees,
                &filter,
                doc! {"$unset": {"record.agent_id": ""}},
            )
            .await;
        }
        _ => {}
    }
    let before = read_row(&store.workspaces, &workspace_filter).await;
    let agents_before = read_children(&store.agents, &children).await;
    let trees_before = read_children(&store.worktrees, &children).await;
    let history = if agents_before.is_empty() {
        vec![]
    } else {
        store.agent_log(&child.id, 0, 20).await.unwrap()
    };
    let result = remove().await;
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let label = format!("{proved} {victim:?} {phase:?} {timing:?}");
    let after = read_row(&store.workspaces, &workspace_filter).await;
    match victim {
        Empty | Terminal if proved => {
            let removed = result.unwrap_or_else(|error| panic!("{label}: {error}"));
            assert_eq!(removed.status, WorkspaceStatus::Removed, "{label}");
            assert_eq!(removed.revision, removing.revision + 1);
            assert_eq!(removed.id, removing.id);
            assert_eq!(removed.name, removing.name);
            assert_eq!(events.len(), 1);
            assert_eq!(
                events[0].kind,
                SandboxEventKind::WorkspaceRemoved {
                    workspace_id: workspace.id.clone()
                }
            );
            assert_eq!(remove().await, Ok(removed.clone()));
            assert_eq!(read_row(&store.workspaces, &workspace_filter).await, after);
            if matches!(victim, Empty) {
                let event_filter = doc! {"sandbox_id": parent.id.as_str()};
                let event = read_row(&store.sandbox_events, &event_filter).await;
                assert!(!read_row(&store.sandboxes, &parent_filter)
                    .await
                    .contains_key("pending_dir_tombstones"));
                let corrupt =
                    doc! {"_id": "agt_removed_corrupt", "workspace_id": workspace.id.as_str()};
                store.agents.insert_one(corrupt.clone()).await.unwrap();
                for status in [
                    SandboxStatus::Active,
                    SandboxStatus::Failed,
                    SandboxStatus::Provisioning,
                    SandboxStatus::Pausing,
                    SandboxStatus::Paused,
                    SandboxStatus::Reviving,
                    SandboxStatus::Rotating,
                    SandboxStatus::Retiring,
                    SandboxStatus::Retired,
                ] {
                    write_row(
                        &store.sandboxes,
                        &parent_filter,
                        doc! {"$set": {"status": status.as_str()}},
                    )
                    .await;
                    assert_eq!(remove().await, Ok(removed.clone()), "{status:?}");
                }
                store.sandboxes.delete_one(parent_filter).await.unwrap();
                assert_eq!(remove().await, Ok(removed));
                assert_eq!(read_row(&store.workspaces, &workspace_filter).await, after);
                // The event reader uses the parent row for its sequence high-water mark.
                assert_eq!(
                    store
                        .sandbox_events
                        .count_documents(event_filter.clone())
                        .await
                        .unwrap(),
                    1
                );
                assert_eq!(read_row(&store.sandbox_events, &event_filter).await, event);
                let filter = doc! {"_id": "agt_removed_corrupt"};
                assert_eq!(read_row(&store.agents, &filter).await, corrupt);
                client.database(&name).drop().await.unwrap();
                return;
            }
        }
        _ => {
            match victim {
                MissingVictim | UnprovedDelete => {
                    assert_eq!(result, Err(SandboxStoreError::Conflict), "{label}")
                }
                CorruptLineage => assert!(
                    matches!(result, Err(SandboxStoreError::Corrupt(_))),
                    "{label}: {result:?}"
                ),
                _ => assert_eq!(result, Err(SandboxStoreError::SandboxNotReady), "{label}"),
            }
            assert_eq!(after, before);
            assert!(events.is_empty());
        }
    }
    for field in [
        "op_lease",
        "workspace_removal_victims",
        "workspace_effect_target",
    ] {
        assert_eq!(after.get(field), before.get(field), "{label} {field}");
    }
    let mut agents_after = read_children(&store.agents, &children).await;
    let mut trees_after = read_children(&store.worktrees, &children).await;
    if proved && matches!(victim, Terminal) {
        for child in [&mut agents_after[0], &mut trees_after[0]] {
            assert_eq!(child.remove("removal_lock_fence"), Some(Bson::Int64(1)));
        }
    }
    assert_eq!(agents_after, agents_before);
    assert_eq!(trees_after, trees_before);
    if !agents_before.is_empty() {
        assert_eq!(store.agent_log(&child.id, 0, 20).await.unwrap(), history);
    }
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    assert!(!read_row(&store.sandboxes, &parent_filter)
        .await
        .contains_key("pending_dir_tombstones"));
    client.database(&name).drop().await.unwrap();
}

async fn read_children(collection: &Collection<Document>, filter: &Document) -> Vec<Document> {
    use futures_util::TryStreamExt as _;
    collection
        .find(filter.clone())
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}
