use super::*;
use crate::store::agent_admission::mongo_integration_tests::{
    c3b_idle_startup_fixture, c3b_independent_idle_startup,
};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};

pub(super) async fn assert_marked_parent_does_not_hide_healthy_startup() {
    let (client, name, store, admission) = c3b_idle_startup_fixture("foreign_parent_markers").await;
    let healthy = c3b_independent_idle_startup(&store, "foreign_parent_independent").await;
    let older = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    assert_ne!(older.sandbox_id, healthy.sandbox_id);
    assert_ne!(older.workspace_id, healthy.workspace_id);
    assert_ne!(older.worktree_id, healthy.worktree_id);
    let ready_at = "2026-09-05T00:00:00Z";
    store
        .agents
        .update_one(
            doc! {"_id": older.id.as_str()},
            doc! {"$set": {"work_ready_at": ready_at, "record.work.ready_at": ready_at}},
        )
        .await
        .unwrap();
    assert!(ready_at < healthy.work.ready_at.as_str());
    store
        .workspaces
        .update_one(
            doc! {"_id": older.workspace_id.as_str()},
            doc! {"$set": {"owner": "foreign-owner", "record.owner": "foreign-owner"},
            "$inc": {"revision": 1_i64, "record.revision": 1_i64}},
        )
        .await
        .unwrap();
    let persisted = store.get_agent(&older.id).await.unwrap().unwrap();

    let shard_id = layer2_core::sandbox_shard_id(older.sandbox_id.as_str());
    let mut buckets = vec![
        shard_id,
        layer2_core::sandbox_shard_id(healthy.sandbox_id.as_str()),
    ];
    buckets.sort_unstable();
    buckets.dedup();
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: older.id.clone(),
        sandbox_id: older.sandbox_id.clone(),
        shard_id,
        placement_revision: scope.placement_revision,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let unmarked = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    assert_eq!(
        unmarked.candidates.as_slice(),
        std::slice::from_ref(&candidate)
    );
    for (collection, id) in [
        (&store.sandboxes, older.sandbox_id.as_str()),
        (&store.workspaces, older.workspace_id.as_str()),
        (&store.worktrees, older.worktree_id.as_str()),
    ] {
        for marker in [
            "owned_workspace_cleanup_admission_v1",
            "channel_reuse_cleanup_execution",
            "ledger_maintenance",
        ] {
            collection
                .update_one(doc! {"_id": id}, doc! {"$set": {marker: true}})
                .await
                .unwrap();
            for _ in 0..2 {
                let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
                assert_eq!(page.candidates.len(), 1, "{marker}");
                assert_eq!(page.candidates[0].id, healthy.id, "{marker}");
                assert!(page.next.is_none(), "{marker}");
            }
            assert!(
                store
                    .claim_in(&scope, &candidate, now, None)
                    .await
                    .map_err(|error| error.store_error)
                    .unwrap()
                    .is_none(),
                "{marker}"
            );
            assert_eq!(
                store.get_agent(&older.id).await.unwrap().as_ref(),
                Some(&persisted)
            );
            collection
                .update_one(doc! {"_id": id}, doc! {"$unset": {marker: ""}})
                .await
                .unwrap();
        }
    }
    assert!(store
        .claim_in(&scope, &candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());
    let failed = store.get_agent(&older.id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert!(failed.operation_lease().is_none());
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    assert_eq!(page.candidates.len(), 1);
    let claim = store
        .claim_in(&scope, &page.candidates[0], now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(claim.agent.id, healthy.id);
    client.database(&name).drop().await.unwrap();
}
