use super::*;
use crate::profiles::WorkspaceProfileRef;
use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
use crate::sandbox::store::workspace_worker::tests::workspace;
use crate::WorkspaceProfileId;

#[tokio::test]
async fn workspace_is_discoverable_at_canonical_expiry_without_a_heartbeat() {
    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let proposed = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_initial_claim".into()),
            revision: 1,
        },
    );
    store.create_workspace(proposed.clone()).await.unwrap();

    let shard = crate::sandbox_shard_id(parent.id.as_str());
    let original = WorkScope {
        member_instance_id: "departed",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let successor = WorkScope {
        member_instance_id: "successor",
        ..original
    };
    let at = |offset| {
        crate::rfc3339_at(
            std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(
                    crate::seconds_from_rfc3339(NOW).unwrap() + offset,
                ),
        )
    };
    let due = store
        .due_workspace_work_in(&original, NOW, None, 10)
        .await
        .unwrap();
    let claimed = store
        .claim_workspace_work_in(&original, &due.candidates[0], at(0), at(15))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.work.lease.as_ref().unwrap().expires_at, at(5));
    assert_eq!(
        store.get_workspace(&proposed.id).await.unwrap(),
        Some(claimed)
    );
    assert!(store
        .due_workspace_work_in(&successor, &at(4), None, 10)
        .await
        .unwrap()
        .candidates
        .is_empty());

    let due = store
        .due_workspace_work_in(&successor, &at(5), None, 10)
        .await
        .unwrap();
    let taken_over = store
        .claim_workspace_work_in(&successor, &due.candidates[0], at(5), at(20))
        .await
        .unwrap()
        .unwrap();
    let lease = taken_over.work.lease.as_ref().unwrap();
    assert_eq!(lease.holder, "successor");
    assert_eq!(lease.expires_at, at(10));
    assert_eq!(
        store.get_workspace(&proposed.id).await.unwrap(),
        Some(taken_over)
    );
}

#[tokio::test]
async fn workspace_renewal_expires_with_the_operation_and_fences_successors() {
    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let proposed = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_renewal".into()),
            revision: 1,
        },
    );
    store.create_workspace(proposed.clone()).await.unwrap();
    let at = |offset| {
        crate::rfc3339_at(
            std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(
                    crate::seconds_from_rfc3339(NOW).unwrap() + offset,
                ),
        )
    };
    let claim = |holder: &'static str, offset| {
        let store = &store;
        let id = &proposed.id;
        async move {
            store
                .claim_workspace_work(id, holder, at(offset), at(offset + 15))
                .await
        }
    };
    let first = claim("original", 0).await.unwrap().unwrap();
    let renew = async |claimed: &Workspace, offset| {
        store
            .renew_workspace_authority(claimed, &at(offset), &at(offset + 15))
            .await
    };
    let grant = renew(&first, 3).await.unwrap().unwrap();
    assert_eq!(grant.expires_at, at(8));
    assert_eq!(grant.valid_for, ActiveOpLease::LEASE_DURATION);
    let before = store.get_workspace(&first.id).await.unwrap().unwrap();
    assert_eq!(before.work.lease.as_ref().unwrap().expires_at, at(8));
    let first_fence = store.lock().workspace_effects[&first.id].lease.op_fence;
    assert_eq!(renew(&first, 8).await.unwrap(), None);
    assert_eq!(store.get_workspace(&first.id).await.unwrap(), Some(before));

    let reacquired = claim("original", 8).await.unwrap().unwrap();
    let second_fence = store.lock().workspace_effects[&first.id].lease.op_fence;
    assert!(second_fence > first_fence);
    assert_eq!(renew(&first, 9).await.unwrap(), None);
    assert_eq!(
        renew(&reacquired, 9).await.unwrap().unwrap().expires_at,
        at(14)
    );

    let successor = claim("successor", 14).await.unwrap().unwrap();
    let lease = store.lock().workspace_effects[&first.id].lease.clone();
    assert!(lease.op_fence > second_fence);
    assert_eq!(lease.originating_fence(), first_fence);
    assert_eq!(renew(&reacquired, 15).await.unwrap(), None);
    assert_eq!(
        store.get_workspace(&first.id).await.unwrap(),
        Some(successor.clone())
    );
    let original = store.lock().workspace_effects.remove(&first.id).unwrap();
    assert_eq!(renew(&successor, 16).await.unwrap(), None);
    assert_eq!(
        store.get_workspace(&first.id).await.unwrap(),
        Some(successor.clone())
    );
    store.lock().workspace_effects.insert(first.id, original);
    assert_eq!(
        renew(&successor, 16).await.unwrap().unwrap().expires_at,
        at(21)
    );
}
