use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot},
    rfc3339_at,
    sandbox::{
        store::{PageRequest, SandboxReconciliationStore, WorkspaceStore, WorkspaceWorkerStore},
        Sandbox, Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
        WorkspaceWorkStep,
    },
    sandbox_shard_id, WorkspaceId, WorkspaceProfileId,
};
use mongodb::bson::{doc, Document};

use crate::store::sandbox_maintenance::mongo_integration_tests::fixture;

use super::mongo_fixture::Fixture;

pub(super) async fn assert_workspace_and_reconciliation(scope: &WorkScope<'_>, members: usize) {
    let test = Fixture::new().await;
    let mut cases = vec![
        ("sbx-e2-16", "workspace-local-1", "2026-09-06T00:00:00Z"),
        ("sbx-e2-16", "workspace-local-2", "2026-09-06T00:00:00Z"),
        ("sbx-e2-47", "workspace-local-3", "2026-09-06T00:00:00Z"),
    ];
    if members > 1 {
        cases.extend([
            ("sbx-e2-01", "workspace-foreign-1", "2026-09-05T00:00:00Z"),
            ("sbx-e2-03", "workspace-foreign-2", "2026-09-05T00:00:00Z"),
        ]);
    }
    let mut parents = BTreeMap::new();
    for (parent_id, workspace_id, ready_at) in cases {
        if let std::collections::btree_map::Entry::Vacant(entry) = parents.entry(parent_id) {
            entry.insert(parent_with_shard(&test, parent_id).await);
        }
        test.store
            .create_workspace(pending_workspace(
                &parents[parent_id],
                workspace_id,
                ready_at,
            ))
            .await
            .unwrap();
    }
    test.take_commands("workspaces");

    let now = SystemTime::now();
    let ready_through = rfc3339_at(now);
    let expires_at = rfc3339_at(now + Duration::from_secs(60));
    let mut cursor = None;
    let mut discovered = Vec::new();
    for expected in [
        "workspace-local-1",
        "workspace-local-2",
        "workspace-local-3",
    ] {
        let page = test
            .store
            .due_workspace_work_in(scope, &ready_through, cursor.as_ref(), 1)
            .await
            .unwrap();
        assert_eq!(page.candidates.len(), 1);
        let candidate = page.candidates.into_iter().next().unwrap();
        assert_eq!(candidate.id.id.as_str(), expected);
        assert!(scope.accepts(&candidate));
        cursor = page.next;
        discovered.push(candidate);
    }
    let cursor = cursor.expect("a full Workspace page offers a continuation");
    assert_eq!(cursor.after.1, discovered[2].id.id);
    let end = test
        .store
        .due_workspace_work_in(scope, &ready_through, Some(&cursor), 1)
        .await
        .unwrap();
    assert!(end.candidates.is_empty());
    assert!(end.next.is_none());
    assert_eq!(
        test.assert_scoped_queries("Workspace", members, "workspaces", scope.buckets)
            .await,
        4
    );
    assert_eq!(discovered[0].sandbox_id, discovered[1].sandbox_id);
    assert_ne!(discovered[1].sandbox_id, discovered[2].sandbox_id);

    let candidate = &discovered[0];
    let stale = WorkScope {
        placement_revision: scope.placement_revision + 1,
        ..*scope
    };
    assert!(test
        .store
        .claim_workspace_work_in(&stale, candidate, ready_through.clone(), expires_at.clone())
        .await
        .unwrap()
        .is_none());
    assert!(test.take_commands("workspaces").is_empty());
    let (left, right) = tokio::join!(
        test.store.claim_workspace_work_in(
            scope,
            candidate,
            ready_through.clone(),
            expires_at.clone()
        ),
        test.store
            .claim_workspace_work_in(scope, candidate, ready_through, expires_at),
    );
    let mut winners = [left.unwrap(), right.unwrap()].into_iter().flatten();
    let winner = winners.next().expect("one Workspace claim commits");
    assert!(winners.next().is_none());
    assert_eq!(winner.id, candidate.id.id);
    assert_eq!(winner.sandbox_id, candidate.sandbox_id);
    assert_eq!(
        winner.work.lease.as_ref().unwrap().holder,
        scope.member_instance_id
    );
    test.take_commands("sandboxes");

    let mut cursor = None;
    for expected in ["sbx-e2-16", "sbx-e2-47"] {
        let page = test
            .store
            .sandbox_runtime_authority_in(
                scope,
                &ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after: PageRequest::new(1, cursor).unwrap(),
                },
            )
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id.as_str(), expected);
        cursor = page.next;
    }
    assert!(cursor.is_none());
    assert_eq!(
        test.assert_scoped_queries("Reconciliation", members, "sandboxes", scope.buckets)
            .await,
        2
    );
    let empty = WorkScope {
        buckets: &[],
        ..*scope
    };
    assert!(test
        .store
        .sandbox_runtime_authority_in(
            &empty,
            &ScopedCursor {
                placement_revision: empty.placement_revision,
                after: PageRequest::new(1, None).unwrap(),
            }
        )
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(test.take_commands("sandboxes").is_empty());

    test.db.drop().await.unwrap();
}

async fn parent_with_shard(test: &Fixture, parent_id: &str) -> Sandbox {
    let (parent, _) = fixture(&test.store, parent_id).await;
    assert_eq!(
        test.db
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": parent_id},
                doc! {"$set": {"shard_id": i32::from(sandbox_shard_id(parent_id))}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    parent
}

pub(super) fn pending_workspace(parent: &Sandbox, id: &str, ready_at: &str) -> Workspace {
    Workspace {
        id: WorkspaceId(id.into()),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_fixture".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory { name: id.into() },
                name: id.into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: id.into(),
        path: format!("/home/cma/{id}"),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(WorkspaceWorkStep::Prepare, ready_at.into()),
        next_worktree_number: 1,
        created_at: ready_at.into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

pub(super) async fn assert_workspace_rebalance() {
    use crate::agent_manager::shard_router::ShardRouter;
    use layer2_core::agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
    };
    use tokio::time::Instant;

    fn confirm(router: &ShardRouter, sequence: u64, members: &[&str]) {
        let now = Instant::now();
        let members = members
            .iter()
            .map(|id| Member {
                instance_id: (*id).into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "https://example.invalid".into(),
                expires_at_ms: 60_000,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            })
            .collect();
        router
            .replace_membership(
                &MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence,
                    routing_generation: sequence,
                    sample_started_at: now,
                    valid_until: now + Duration::from_secs(60),
                    membership: Membership { now_ms: 0, members },
                }),
                now,
            )
            .unwrap();
    }

    let test = Fixture::new().await;
    let parent = parent_with_shard(&test, "sbx-e2-rebalance-0731").await;
    assert_eq!(sandbox_shard_id(parent.id.as_str()), 4);
    let child = pending_workspace(&parent, "workspace-moving", "2026-09-06T00:00:00Z");
    test.store.create_workspace(child.clone()).await.unwrap();

    let former = ShardRouter::new("a".into());
    let successor = ShardRouter::new("b".into());
    confirm(&former, 1, &["a"]);
    let original = former.snapshot(Instant::now()).unwrap();
    let original_scope = original.work_scope().unwrap();
    let now = SystemTime::now();
    let ready_through = rfc3339_at(now);
    let expires_at = rfc3339_at(now + Duration::from_secs(60));
    let page = test
        .store
        .due_workspace_work_in(&original_scope, &ready_through, None, 1)
        .await
        .unwrap();
    assert_eq!(page.candidates.len(), 1);
    let stale_candidate = &page.candidates[0];
    assert_eq!(stale_candidate.id.id, child.id);
    assert_eq!(stale_candidate.shard_id, 4);
    test.take_commands("workspaces");

    confirm(&former, 2, &["a", "b"]);
    confirm(&successor, 2, &["a", "b"]);
    let changed = former.snapshot(Instant::now()).unwrap();
    let changed_scope = changed.work_scope().unwrap();
    assert!(!changed_scope.buckets.contains(&4));
    assert!(test
        .store
        .claim_workspace_work_in(
            &changed_scope,
            stale_candidate,
            ready_through.clone(),
            expires_at.clone()
        )
        .await
        .unwrap()
        .is_none());
    assert!(test.take_commands("workspaces").is_empty());

    let new = successor.snapshot(Instant::now()).unwrap();
    let new_scope = new.work_scope().unwrap();
    assert!(new_scope.buckets.contains(&4));
    let page = test
        .store
        .due_workspace_work_in(&new_scope, &ready_through, None, 1)
        .await
        .unwrap();
    assert_eq!(page.candidates.len(), 1);
    let candidate = &page.candidates[0];
    assert_eq!(candidate.id.id, child.id);
    let winner = test
        .store
        .claim_workspace_work_in(&new_scope, candidate, ready_through, expires_at)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(winner.id, child.id);
    assert_eq!(winner.work.lease.unwrap().holder, "b");
    test.db.drop().await.unwrap();
}
