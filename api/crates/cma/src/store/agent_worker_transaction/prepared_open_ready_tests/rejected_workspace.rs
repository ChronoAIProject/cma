use super::*;

pub(super) async fn assert_foreign_workspace_settles_startup() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_native_startup_fixture;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter, WorktreeStore};

    let (client, name, store, admission, command_id) =
        c3b_native_startup_fixture("foreign_workspace").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let lease = agent.operation_lease().unwrap().clone();
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    store
        .workspaces
        .update_one(
            doc! {"_id": agent.workspace_id.as_str()},
            doc! {"$set": {"owner": "foreign-owner", "record.owner": "foreign-owner"},
            "$inc": {"revision": 1_i64, "record.revision": 1_i64}},
        )
        .await
        .unwrap();
    let workspace = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let bucket = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &[bucket],
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    let [candidate] = page.candidates.as_slice() else {
        panic!("expected exactly one startup candidate");
    };
    assert_eq!(candidate.id, agent.id);
    let wrong = WorkScope {
        placement_revision: 2,
        ..scope
    };
    assert!(store
        .claim_in(&wrong, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().as_ref(),
        Some(&agent)
    );
    for _ in 0..2 {
        assert!(store
            .claim_in(&scope, candidate, now, None)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .is_none());
    }
    let failed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "agent_lineage_invalid"
    );
    assert_eq!(failed.operation_fence(), lease.op_fence);
    assert!(failed.operation_lease().is_none());
    assert!(failed.work.receipts.is_empty());
    assert_eq!(
        failed.conversation.last_seq,
        agent.conversation.last_seq + 1
    );
    assert_eq!(
        store.get_worktree(&agent.worktree_id).await.unwrap(),
        Some(tree)
    );
    assert_eq!(
        store.get_workspace(&agent.workspace_id).await.unwrap(),
        Some(workspace)
    );
    let command = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get_str("status").unwrap(), "failed");
    assert_eq!(
        command.get_i64("startup_failure_fence").unwrap(),
        i64::try_from(lease.op_fence).unwrap()
    );
    assert!(store
        .due_in(&scope, now, None, 1, filter)
        .await
        .unwrap()
        .candidates
        .is_empty());
    client.database(&name).drop().await.unwrap();
}
