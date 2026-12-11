use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_control_concurrent_stop_schedules_once_and_replays_exactly() {
    let (client, name) = database("agent_control_stop").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let (_, _, claimed) = claimed_agent_work_fixture(&store, "control_stop").await;
    let request = AgentStopRequest {
        target: AgentControlTarget::from(&claimed),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    };
    let mut tasks = Vec::new();
    for _ in 0..16 {
        let store = Arc::clone(&store);
        let request = request.clone();
        tasks.push(tokio::spawn(async move {
            store.schedule_agent_stop(request).await.unwrap()
        }));
    }
    let mut scheduled_count = 0;
    let mut winner = None;
    for task in tasks {
        match task.await.unwrap() {
            AgentControlResult::Scheduled(agent) => {
                scheduled_count += 1;
                winner = Some(agent);
            }
            AgentControlResult::Existing(agent) => {
                winner.get_or_insert(agent);
            }
        };
    }
    assert_eq!(scheduled_count, 1);
    let winner = winner.unwrap();
    assert_eq!(winner.requested_stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(winner.status, AgentStatus::Stopping);
    let lease = winner.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    assert_eq!(lease.op_fence, winner.operation_fence());
    assert!(lease.op_fence > claimed.operation_fence());
    assert!(winner.work.lease.is_none());
    assert_eq!(
        store.schedule_agent_stop(request.clone()).await.unwrap(),
        AgentControlResult::Existing(winner.clone())
    );
    let mut changed = request;
    changed.reason = AgentStopReason::Operator;
    assert_eq!(
        store.schedule_agent_stop(changed).await,
        Err(AgentControlStoreError::StopReasonConflict)
    );
    assert_eq!(store.get_agent(&winner.id).await.unwrap(), Some(winner));

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_control_delete_schedules_once_and_hides_foreign_owners() {
    use crate::store::work_claim_authority::LEDGER_MAINTENANCE_FIELD;

    let (client, name) = database("agent_control_delete").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, _, claimed) = claimed_agent_work_fixture(&store, "control_delete").await;
    let expected_revision = claimed.revision;
    let mut stopped = claimed;
    stopped.work.settle(MINUTE.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            MINUTE.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    store
        .save_agent(expected_revision, stopped.clone())
        .await
        .unwrap();
    let request = AgentDeleteRequest {
        target: AgentControlTarget::from(&stopped),
        requested_at: TWO_MINUTES.into(),
    };
    let mut foreign = request.clone();
    foreign.target.owner = SubjectId("another-owner".into());
    assert_eq!(
        store.schedule_agent_delete(foreign).await,
        Err(AgentControlStoreError::NotFound)
    );

    let agent_key = doc! {"_id": stopped.id.as_str()};
    let parent_key = doc! {"_id": parent.id.as_str()};
    let before = store.agents.find_one(agent_key.clone()).await.unwrap();
    let mut hold = Document::new();
    hold.insert(LEDGER_MAINTENANCE_FIELD, doc! {"phase": "requested"});
    store
        .sandboxes
        .update_one(parent_key.clone(), doc! {"$set": hold.clone()})
        .await
        .unwrap();
    let parent_held = store.sandboxes.find_one(parent_key.clone()).await.unwrap();
    assert_eq!(
        store.schedule_agent_delete(request.clone()).await,
        Err(AgentControlStoreError::Conflict)
    );
    assert_eq!(
        store.agents.find_one(agent_key.clone()).await.unwrap(),
        before
    );
    assert_eq!(
        store.sandboxes.find_one(parent_key.clone()).await.unwrap(),
        parent_held
    );

    store
        .sandboxes
        .update_one(parent_key.clone(), doc! {"$unset": hold.clone()})
        .await
        .unwrap();
    let scheduled = match store.schedule_agent_delete(request.clone()).await.unwrap() {
        AgentControlResult::Scheduled(agent) => agent,
        AgentControlResult::Existing(_) => panic!("new delete must be scheduled"),
    };
    assert_eq!(scheduled.status, AgentStatus::Deleting);
    let lease = scheduled.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
    assert_eq!(lease.op_fence, scheduled.operation_fence());
    assert!(lease.op_fence > stopped.operation_fence());
    store
        .sandboxes
        .update_one(parent_key.clone(), doc! {"$set": hold})
        .await
        .unwrap();
    let agent_scheduled = store.agents.find_one(agent_key.clone()).await.unwrap();
    let parent_held = store.sandboxes.find_one(parent_key.clone()).await.unwrap();
    assert_eq!(
        store.schedule_agent_delete(request).await.unwrap(),
        AgentControlResult::Existing(scheduled)
    );
    assert_eq!(
        store.agents.find_one(agent_key).await.unwrap(),
        agent_scheduled
    );
    assert_eq!(
        store.sandboxes.find_one(parent_key).await.unwrap(),
        parent_held
    );

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_control_receipts_and_lineage_fences_survive_worker_progression() {
    let (client, name) = database("agent_control_receipts").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, worktree, claimed) = claimed_agent_work_fixture(&store, "receipts").await;
    let workspace_before = store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let request = AgentStopRequest {
        target: AgentControlTarget::from(&claimed),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    };
    let scheduled = store
        .schedule_agent_stop(request)
        .await
        .unwrap()
        .into_agent();

    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
    assert_eq!(
        store.get_workspace(&workspace_before.id).await.unwrap(),
        Some(workspace_before.clone())
    );
    assert_eq!(
        store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree.clone())
    );

    let agent_document = store
        .agents
        .find_one(doc! { "_id": scheduled.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    let stop_receipt = agent_document.get(STOP_RECEIPT_FIELD).unwrap().clone();
    assert!(agent_document.get(DELETE_RECEIPT_FIELD).is_none());
    let markers = [
        store
            .worktrees
            .find_one(doc! { "_id": scheduled.worktree_id.as_str() })
            .await
            .unwrap()
            .unwrap(),
        store
            .workspaces
            .find_one(doc! { "_id": scheduled.workspace_id.as_str() })
            .await
            .unwrap()
            .unwrap(),
        store
            .sandboxes
            .find_one(doc! { "_id": scheduled.sandbox_id.as_str() })
            .await
            .unwrap()
            .unwrap(),
    ];
    let marker = markers[0].get_str("last_agent_control_operation").unwrap();
    assert!(marker.starts_with("ctl_"));
    assert!(markers
        .iter()
        .all(|document| { document.get_str("last_agent_control_operation").ok() == Some(marker) }));

    let mut advanced_workspace = workspace_before;
    let expected_workspace_revision = advanced_workspace.revision;
    advanced_workspace.next_worktree_number += 1;
    advanced_workspace.revision += 1;
    store
        .save_workspace(expected_workspace_revision, advanced_workspace.clone())
        .await
        .unwrap();
    let advanced_workspace_document = store
        .workspaces
        .find_one(doc! { "_id": advanced_workspace.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        advanced_workspace_document
            .get_str("last_agent_control_operation")
            .unwrap(),
        marker
    );

    let claimed_stop = claim_control_fixture(&store, &scheduled, "stop-worker", MINUTE).await;
    let stop_lease = claimed_stop.operation_lease().unwrap();
    assert_eq!(stop_lease.op_kind, MajorOpKind::StopAgent);
    let stop_fence = stop_lease.op_fence;
    let mut stopped = claimed_stop.clone();
    stopped.work.settle(MINUTE.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            MINUTE.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    stopped.conversation.last_seq += 1;
    let mut failed_worktree = worktree;
    let expected_worktree_revision = failed_worktree.revision;
    failed_worktree.transition(WorktreeStatus::Failed).unwrap();
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed_stop.revision,
            holder: "stop-worker".into(),
            fence: stop_fence,
            agent: stopped.clone(),
            worktree: Some(VersionedWorktree {
                expected_revision: expected_worktree_revision,
                worktree: failed_worktree.clone(),
            }),
            appended_at: MINUTE.into(),
            sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
                agent_id: stopped.id.clone(),
                from: AgentStatus::Stopping,
                to: AgentStatus::Stopped,
            }),
            agent_logs: vec![AgentLogKind::Stopped {
                reason: AgentStopReason::Owner.as_str().into(),
            }],
        })
        .await
        .unwrap();
    let after_stop = store
        .agents
        .find_one(doc! { "_id": stopped.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_stop.get(STOP_RECEIPT_FIELD), Some(&stop_receipt));

    let deleting = store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: TWO_MINUTES.into(),
        })
        .await
        .unwrap()
        .into_agent();
    let after_delete_request = store
        .agents
        .find_one(doc! { "_id": deleting.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after_delete_request.get(STOP_RECEIPT_FIELD),
        Some(&stop_receipt)
    );
    let delete_receipt = after_delete_request
        .get(DELETE_RECEIPT_FIELD)
        .unwrap()
        .clone();

    let claimed_delete =
        claim_control_fixture(&store, &deleting, "delete-worker", TWO_MINUTES).await;
    let delete_lease = claimed_delete.operation_lease().unwrap();
    assert_eq!(delete_lease.op_kind, MajorOpKind::DeleteAgent);
    let delete_fence = delete_lease.op_fence;
    assert!(delete_fence > stop_fence);
    failed_worktree.status = WorktreeStatus::Removed;
    replace_worktree_fixture(&store, &failed_worktree).await;
    let mut deleted = claimed_delete.clone();
    deleted.work.settle(TWO_MINUTES.into());
    deleted
        .transition(AgentStatus::Deleted, TWO_MINUTES.into(), None)
        .unwrap();
    deleted.conversation.last_seq += 1;
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed_delete.revision,
            holder: "delete-worker".into(),
            fence: delete_fence,
            agent: deleted.clone(),
            worktree: None,
            appended_at: TWO_MINUTES.into(),
            sandbox_event: Some(SandboxEventKind::AgentDeleted {
                agent_id: deleted.id.clone(),
            }),
            agent_logs: vec![AgentLogKind::Deleted],
        })
        .await
        .unwrap();
    let after_deleted = store
        .agents
        .find_one(doc! { "_id": deleted.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_deleted.get(STOP_RECEIPT_FIELD), Some(&stop_receipt));
    assert_eq!(
        after_deleted.get(DELETE_RECEIPT_FIELD),
        Some(&delete_receipt)
    );

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_control_delete_is_refused_unwritten_while_a_stop_is_unfinished() {
    let (client, name) = database("agent_control_delete_stopping").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, _, claimed) = claimed_agent_work_fixture(&store, "delete_stopping").await;
    assert_eq!(parent.status, SandboxStatus::Active);
    let stopping = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&claimed),
            reason: AgentStopReason::Owner,
            requested_at: NOW.into(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(stopping.status, AgentStatus::Stopping);

    // Before a worker claims the Stop and while one holds it, the Stop has no
    // finality evidence, so Delete is refused and nothing is written.
    let agent_key = doc! {"_id": stopping.id.as_str()};
    let mut unfinished = stopping.clone();
    for claimed_by_a_worker in [false, true] {
        if claimed_by_a_worker {
            unfinished = claim_control_fixture(&store, &stopping, "stop-worker", MINUTE).await;
        }
        let before = store.agents.find_one(agent_key.clone()).await.unwrap();
        assert_eq!(
            store
                .schedule_agent_delete(AgentDeleteRequest {
                    target: AgentControlTarget::from(&unfinished),
                    requested_at: MINUTE.into(),
                })
                .await,
            Err(AgentControlStoreError::StatusConflict {
                status: AgentStatus::Stopping
            }),
            "claimed by a worker: {claimed_by_a_worker}"
        );
        assert_eq!(
            store.agents.find_one(agent_key.clone()).await.unwrap(),
            before
        );
    }

    client.database(&name).drop().await.unwrap();
}

async fn claim_control_fixture(
    store: &MongoSandboxStore,
    agent: &Agent,
    member: &str,
    at: &str,
) -> Agent {
    let key = doc! {"_id": agent.id.as_str(), "revision": i64::try_from(agent.revision).unwrap()};
    let row = store.agents.find_one(key.clone()).await.unwrap().unwrap();
    let mut lease: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(lease.lease_until_ms, 0);
    let admitted_at = i64::try_from(layer2_core::seconds_from_rfc3339(at).unwrap()).unwrap() * 1000;
    lease.owner_member = member.into();
    lease.lease_until_ms =
        admitted_at + i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
    let update = store
        .agents
        .update_one(
            key,
            doc! {"$set": {"op_lease": mongodb::bson::serialize_to_document(&lease).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(update.modified_count, 1);
    let mut claimed = agent.clone();
    claimed.hydrate_operation_lease(Some(lease));
    claimed
}
