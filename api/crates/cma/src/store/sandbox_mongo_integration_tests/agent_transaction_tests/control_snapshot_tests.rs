use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn displaced_agent_lease_uses_the_server_clock_and_exact_held_row() {
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

    let (client, name) = database("displaced_agent_lease").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (_, _, agent) = claimed_agent_work_fixture(&store, "displaced_lease").await;
    let mut lease = operation_lease("displaced-stop", MajorOpKind::StopAgent, NOW);
    lease.lease_until_ms = i64::MAX;

    let query = doc! {"_id": agent.id.as_str()};
    let store_lease = |value| {
        store
            .agents
            .update_one(query.clone(), doc! {"$set": {"op_lease": value}})
    };
    let mut rollback = lease.clone();
    rollback.phase = OpExecPhase::FencingRollback;
    let executing = mongodb::bson::serialize_to_document(&lease).unwrap();
    let fencing = mongodb::bson::serialize_to_document(&rollback).unwrap();

    store_lease(executing.clone()).await.unwrap();
    assert!(!store
        .release_displaced_agent_operation_lease(&agent.id, &rollback)
        .await
        .unwrap());
    let mut wrong_owner = lease.clone();
    wrong_owner.owner_member = "other-member".into();
    assert!(!store
        .release_displaced_agent_operation_lease(&agent.id, &wrong_owner)
        .await
        .unwrap());

    let mut floating_end = fencing.clone();
    floating_end.insert("lease_until_ms", i64::MAX as f64);
    store_lease(floating_end).await.unwrap();
    assert!(!store
        .release_displaced_agent_operation_lease(&agent.id, &lease)
        .await
        .unwrap());

    store_lease(fencing.clone()).await.unwrap();
    assert!(store
        .release_displaced_agent_operation_lease(&agent.id, &lease)
        .await
        .unwrap());
    assert!(!store
        .release_displaced_agent_operation_lease(&agent.id, &rollback)
        .await
        .unwrap());
    let stored = store.agents.find_one(query).await.unwrap().unwrap();
    let mut stored_lease = stored.get_document("op_lease").unwrap().clone();
    let ended = stored_lease.insert("lease_until_ms", i64::MAX).unwrap();
    assert!(matches!(ended, Bson::Int64(ms) if (1..i64::MAX).contains(&ms)));
    assert_eq!(stored_lease, fencing);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_control_snapshot_requires_exact_receipt_and_current_parents() {
    let (client, name) = database("agent_control_snapshot").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (_, _, claimed) = claimed_agent_work_fixture(&store, "snapshot").await;
    let request = AgentStopRequest {
        target: AgentControlTarget::from(&claimed),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    };
    let operation =
        ControlOperation::for_owner_request(ControlRequest::Stop(request.clone())).unwrap();
    let scheduled = store
        .schedule_agent_stop(request)
        .await
        .unwrap()
        .into_agent();
    assert_eq!(scheduled.status, AgentStatus::Stopping);
    assert!(scheduled.operation_fence() > claimed.operation_fence());

    let mut session = client.start_session().snapshot(true).await.unwrap();
    let snapshot = load_control_snapshot(&store, operation.request.target(), &mut session, true)
        .await
        .unwrap();
    assert!(control_snapshot_matches(&operation, &scheduled, &snapshot));

    let stopped = settle_stopped_snapshot(&store, &scheduled).await;

    let mut session = client.start_session().snapshot(true).await.unwrap();
    let stopped_snapshot =
        load_control_snapshot(&store, operation.request.target(), &mut session, true)
            .await
            .unwrap();
    assert!(control_snapshot_matches(
        &operation,
        &scheduled,
        &stopped_snapshot
    ));
    let delete_request = AgentDeleteRequest {
        target: AgentControlTarget::from(&stopped),
        requested_at: TWO_MINUTES.into(),
    };
    let delete_operation =
        ControlOperation::for_owner_request(ControlRequest::Delete(delete_request.clone()))
            .unwrap();
    let deleting = store
        .schedule_agent_delete(delete_request)
        .await
        .unwrap()
        .into_agent();
    assert_eq!(deleting.status, AgentStatus::Deleting);
    assert!(deleting.operation_fence() > stopped.operation_fence());
    let delete_lease = deleting.operation_lease().unwrap().clone();
    let mut session = client.start_session().snapshot(true).await.unwrap();
    let deleting_snapshot =
        load_control_snapshot(&store, operation.request.target(), &mut session, true)
            .await
            .unwrap();
    assert!(operation.was_recorded(&deleting_snapshot.receipts, &scheduled));
    assert!(!control_snapshot_matches(
        &operation,
        &scheduled,
        &deleting_snapshot
    ));
    assert!(control_snapshot_matches(
        &delete_operation,
        &deleting,
        &deleting_snapshot
    ));

    let mut deleted = deleting.clone();
    deleted
        .transition(AgentStatus::Deleted, TWO_MINUTES.into(), None)
        .unwrap();
    deleted.work.settle(TWO_MINUTES.into());
    let mut fields = agent_replacement_fields(&deleted).unwrap();
    fields.insert(
        "agent_settled_operation",
        doc! {
            "operation_id": &delete_lease.op_id,
            "op_fence": i64::try_from(delete_lease.op_fence).unwrap(),
            "observation_generation": i64::try_from(deleted.revision).unwrap(),
        },
    );
    fields.insert(
        "agent_delete_finality",
        doc! {"kind": "offline", "sandbox_fence": 1_i64},
    );
    let changed = store.agents.update_one(
        doc! {"_id": deleted.id.as_str(), "revision": i64::try_from(deleting.revision).unwrap()},
        doc! {"$set": fields},
    ).await.unwrap();
    assert_eq!(changed.modified_count, 1);
    let mut session = client.start_session().snapshot(true).await.unwrap();
    let deleted_snapshot =
        load_control_snapshot(&store, operation.request.target(), &mut session, true)
            .await
            .unwrap();
    assert!(operation.was_recorded(&deleted_snapshot.receipts, &scheduled));
    assert!(!control_snapshot_matches(
        &operation,
        &scheduled,
        &deleted_snapshot
    ));
    assert!(control_snapshot_matches(
        &delete_operation,
        &deleting,
        &deleted_snapshot
    ));

    store
        .agents
        .update_one(
            doc! { "_id": claimed.id.as_str() },
            doc! { "$unset": { STOP_RECEIPT_FIELD: "" } },
        )
        .await
        .unwrap();
    let mut session = client.start_session().snapshot(true).await.unwrap();
    let no_receipt = load_control_snapshot(&store, operation.request.target(), &mut session, true)
        .await
        .unwrap();
    assert!(!operation.was_recorded(&no_receipt.receipts, &scheduled));
    assert!(!control_snapshot_matches(
        &operation,
        &scheduled,
        &no_receipt
    ));
    assert!(control_snapshot_matches(
        &delete_operation,
        &deleting,
        &no_receipt
    ));

    for (collection, id) in [
        (&store.worktrees, claimed.worktree_id.as_str()),
        (&store.workspaces, claimed.workspace_id.as_str()),
        (&store.sandboxes, claimed.sandbox_id.as_str()),
    ] {
        let original = collection
            .find_one(doc! { "_id": id })
            .await
            .unwrap()
            .unwrap();
        collection
            .update_one(
                doc! { "_id": id },
                doc! { "$set": { "owner": "different-owner" } },
            )
            .await
            .unwrap();
        let mut session = client.start_session().snapshot(true).await.unwrap();
        assert!(matches!(
            load_control_snapshot(&store, operation.request.target(), &mut session, true,).await,
            Err(LineageError::Domain(AgentControlStoreError::Corrupt(_)))
        ));
        collection
            .replace_one(doc! { "_id": id }, original)
            .await
            .unwrap();
    }

    store
        .agents
        .delete_one(doc! { "_id": claimed.id.as_str() })
        .await
        .unwrap();
    let mut session = client.start_session().snapshot(true).await.unwrap();
    assert!(matches!(
        load_control_snapshot(&store, operation.request.target(), &mut session, true,).await,
        Err(LineageError::Domain(AgentControlStoreError::NotFound))
    ));

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_control_parent_fence_conflicts_with_a_concurrent_replacement() {
    let (client, name) = database("agent_control_parent_fence").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (_, _, claimed) = claimed_agent_work_fixture(&store, "parent_fence").await;
    let target = AgentControlTarget::from(&claimed);
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let snapshot = load_control_snapshot(&store, &target, &mut session, false)
        .await
        .unwrap();

    let mut workspace = store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let expected_revision = workspace.revision;
    workspace.next_worktree_number += 1;
    workspace.revision += 1;
    store
        .save_workspace(expected_revision, workspace)
        .await
        .unwrap();

    match fence_control_lineage(
        &store,
        &snapshot,
        "ctl_00000000000000000000000000000000",
        &mut session,
    )
    .await
    {
        Err(LineageError::Domain(AgentControlStoreError::Conflict)) => {}
        Err(LineageError::Driver(error)) if is_transient(&error) => {}
        Err(_) => panic!("stale parent fence returned an unexpected error"),
        Ok(()) => panic!("stale parent fence must not commit"),
    }
    session.abort_transaction().await.unwrap();

    let worktree = store
        .worktrees
        .find_one(doc! { "_id": claimed.worktree_id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert!(worktree.get("last_agent_control_operation").is_none());

    client.database(&name).drop().await.unwrap();
}

pub(super) async fn settle_stopped_snapshot(store: &MongoSandboxStore, scheduled: &Agent) -> Agent {
    // Snapshot tests begin from a recorded Stop and examine its terminal descendant.
    let lease = scheduled.operation_lease().unwrap();
    let mut stopped = scheduled.clone();
    stopped.work.settle(MINUTE.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            MINUTE.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    store
        .save_agent(scheduled.revision, stopped.clone())
        .await
        .unwrap();
    let changed = store.agents.update_one(
        doc! {"_id": stopped.id.as_str(), "revision": i64::try_from(stopped.revision).unwrap(), "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap()},
        doc! {"$set": {"agent_settled_operation": {"operation_id": &lease.op_id, "op_fence": i64::try_from(lease.op_fence).unwrap(), "observation_generation": i64::try_from(stopped.revision).unwrap()}}},
    ).await.unwrap();
    assert_eq!(changed.modified_count, 1);
    assert_eq!(
        store.get_agent(&stopped.id).await.unwrap(),
        Some(stopped.clone())
    );
    stopped
}
