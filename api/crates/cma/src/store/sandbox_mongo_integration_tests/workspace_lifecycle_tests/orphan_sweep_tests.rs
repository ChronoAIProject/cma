use std::time::{Duration, SystemTime, UNIX_EPOCH};

use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::retirement_archive::RetirementArchiveRequirement;
use layer2_core::{rfc3339_at, seconds_from_rfc3339};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::SandboxAdapter;

use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::binding_lifecycle_test_support::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::store::sandbox_mongo_integration_tests::live_sandbox_pages::seal_retiring_fixture;
use crate::store::workspace_worker_store::orphan::OrphanDeferral;
use crate::store::workspaces::workspace_document;

const DISCOVERY_PAGE: u16 = 50;

fn worker(
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter>,
    holder: &str,
) -> Arc<WorkspaceWorker> {
    WorkspaceWorker::new(
        WorkspaceWorkerDependencies { store, adapter },
        WorkspaceWorkerConfig::new(holder, "test"),
    )
}

pub(super) async fn insert(store: &MongoSandboxStore, child: &Workspace) {
    // Seed retained rows a normal parent-guarded insertion would refuse.
    store
        .workspaces
        .insert_one(workspace_document(child).unwrap())
        .await
        .unwrap();
}

fn removing(parent: &Sandbox, id: &str) -> Workspace {
    let mut child = workspace(parent, id, id);
    child.status = WorkspaceStatus::Removing;
    child.work.step = WorkspaceWorkStep::Remove;
    child
}

async fn insert_admitted_removal(store: &MongoSandboxStore, child: &Workspace, admitted_at: i64) {
    // Recreate the rows left when a parent disappears after removal admission.
    let mut lease = ActiveOpLease::successor(
        None,
        format!("workspace:{}:remove:{}", child.id, child.revision),
        MajorOpKind::RemoveWorkspace,
        "workspace-admission".into(),
        admitted_at,
    )
    .unwrap();
    lease.lease_until_ms = admitted_at;
    let mut row = workspace_document(child).unwrap();
    row.insert(
        "op_lease",
        mongodb::bson::serialize_to_bson(&lease).unwrap(),
    );
    row.insert(
        "workspace_removal_victims",
        doc! {"agents": [], "worktrees": []},
    );
    store.workspaces.insert_one(row).await.unwrap();
}

pub(super) async fn mongo_time(store: &MongoSandboxStore) -> SystemTime {
    store
        .client
        .database("admin")
        .run_command(doc! {"hello": 1})
        .await
        .unwrap()
        .get_datetime("localTime")
        .unwrap()
        .to_system_time()
}

pub(super) async fn assert_deferred(
    store: &MongoSandboxStore,
    original: &Workspace,
    start: SystemTime,
) -> Workspace {
    let deferred = store.get_workspace(&original.id).await.unwrap().unwrap();
    assert!(deferred.work.ready_at >= rfc3339_at(start + Duration::from_secs(30)));
    assert!(
        deferred.work.ready_at <= rfc3339_at(mongo_time(store).await + Duration::from_secs(30))
    );
    let mut expected = original.clone();
    expected.revision += 1;
    expected.work.ready_at = deferred.work.ready_at.clone();
    assert_eq!(deferred, expected);
    deferred
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn orphan_workspace_page_does_not_block_healthy_workspace_or_duplicate_a_repair() {
    let (client, name) = database("orphan_sweep").await;
    crate::store::schema::floor_indexes::prepare_test_database(&client.database(&name)).await;
    let first_store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let (peer_client, _) = database("orphan_sweep_peer").await;
    let peer_store = Arc::new(MongoSandboxStore::open(&peer_client, &name).await.unwrap());
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(adapter);
    let first = worker(first_store.clone(), adapter.clone(), "first");
    let peer = worker(peer_store.clone(), adapter.clone(), "peer");
    let routing = DispatchRouting::fixture();
    let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let admitted_at =
        mongodb::bson::DateTime::from_system_time(mongo_time(&peer_store).await).timestamp_millis();

    let missing = retired_sandbox("sbx_orphan_missing");
    let wrong_owner = retired_sandbox("sbx_orphan_wrong_owner");
    let mut mismatched = wrong_owner.clone();
    mismatched.owner = SubjectId("other-owner".into());
    peer_store.create_sandbox(mismatched.clone()).await.unwrap();
    let healthy_parent = retired_sandbox("sbx_orphan_healthy");
    peer_store
        .create_sandbox(healthy_parent.clone())
        .await
        .unwrap();
    let mut healthy = removing(&healthy_parent, "wks_healthy");
    healthy.work.ready_at = MINUTE.into();
    insert_admitted_removal(&peer_store, &healthy, admitted_at).await;
    let mut orphans = Vec::new();
    for index in 0..DISCOVERY_PAGE {
        let parent = if index == 0 { &missing } else { &wrong_owner };
        let child = removing(parent, &format!("wks_orphan_{index:02}"));
        insert_admitted_removal(&peer_store, &child, admitted_at).await;
        orphans.push(child);
    }
    let now = SystemTime::now();
    let page = first_store
        .due_workspace_work_in(&scope, &rfc3339_at(now), None, DISCOVERY_PAGE)
        .await
        .unwrap();
    assert_eq!(
        page.candidates
            .iter()
            .map(|item| &item.id)
            .collect::<Vec<_>>(),
        orphans.iter().collect::<Vec<_>>()
    );
    let next = page.next.unwrap();
    assert_eq!(next.placement_revision, scope.placement_revision);
    let healthy_page = first_store
        .due_workspace_work_in(&scope, &rfc3339_at(now), Some(&next), DISCOVERY_PAGE)
        .await
        .unwrap();
    assert_eq!(healthy_page.candidates.len(), 1);
    assert_eq!(healthy_page.candidates[0].id, healthy);
    assert!(healthy_page.next.is_none());
    let before = mongo_time(&peer_store).await;
    assert_eq!(first.run_due_in(now, &routing).await.unwrap(), 0);
    assert!(backend.requests().await.is_empty());
    assert_eq!(
        peer_store.get_sandbox(&wrong_owner.id).await.unwrap(),
        Some(mismatched)
    );
    assert!(peer_store
        .sandbox_events(&wrong_owner.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    let repaired = &orphans[0];
    let deferred = assert_deferred(&peer_store, repaired, before).await;
    for orphan in &orphans[1..] {
        assert_deferred(&peer_store, orphan, before).await;
    }

    assert_eq!(peer.run_due_in(now, &routing).await.unwrap(), 1);
    assert_eq!(
        peer_store
            .get_workspace(&healthy.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Removed
    );
    drop(first);
    drop(first_store);
    let restarted_store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let restarted = worker(restarted_store.clone(), adapter, "restarted");
    assert_eq!(restarted.run_due_in(now, &routing).await.unwrap(), 0);
    assert!(backend.requests().await.is_empty());

    peer_store.create_sandbox(missing.clone()).await.unwrap();
    assert_eq!(restarted.run_due_in(now, &routing).await.unwrap(), 0);
    assert!(restarted_store
        .due_workspace_work_in(&scope, &rfc3339_at(now), None, DISCOVERY_PAGE)
        .await
        .unwrap()
        .candidates
        .is_empty());
    let retry =
        UNIX_EPOCH + Duration::from_secs(seconds_from_rfc3339(&deferred.work.ready_at).unwrap());
    tokio::time::sleep(
        retry
            .duration_since(mongo_time(&restarted_store).await)
            .unwrap_or_default(),
    )
    .await;
    let now = mongo_time(&restarted_store).await;
    assert!(restarted_store
        .due_workspace_work_in(&scope, &rfc3339_at(now), None, DISCOVERY_PAGE)
        .await
        .unwrap()
        .candidates
        .iter()
        .any(|candidate| candidate.id.id == repaired.id));
    let (first_result, peer_result) = tokio::join!(
        restarted.run_due_in(now, &routing),
        peer.run_due_in(now, &routing),
    );
    assert_eq!(first_result.unwrap() + peer_result.unwrap(), 1);
    let completed = restarted_store
        .get_workspace(&repaired.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completed.status, WorkspaceStatus::Removed);
    assert_eq!(completed.work.next_fence, repaired.work.next_fence + 1);
    let events = peer_store.sandbox_events(&missing.id, 0, 10).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.kind, SandboxEventKind::WorkspaceRemoved { .. }))
            .count(),
        1
    );
    assert!(backend.requests().await.is_empty());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn orphan_workspace_deferral_rechecks_parent_and_fences_stale_child() {
    let (client, name) = database("orphan_deferral").await;
    crate::store::schema::floor_indexes::prepare_test_database(&client.database(&name)).await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (peer_client, _) = database("orphan_deferral_peer").await;
    let peer = MongoSandboxStore::open(&peer_client, &name).await.unwrap();
    let parent = sandbox("sbx_orphan_repaired");
    let child = workspace(&parent, "wks_repaired", "repaired");
    insert(&store, &child).await;
    peer.create_sandbox(parent.clone()).await.unwrap();
    let original_events = peer.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(
        store.defer_orphaned_workspace(&child).await,
        Ok(OrphanDeferral::ParentPresent)
    );
    assert_eq!(
        store.get_workspace(&child.id).await.unwrap(),
        Some(child.clone())
    );
    let buckets = [layer2_core::sandbox_shard_id(parent.id.as_str())];
    let first_scope = WorkScope {
        member_instance_id: "first",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let peer_scope = WorkScope {
        member_instance_id: "peer",
        ..first_scope
    };
    let page = store
        .due_workspace_work_in(&first_scope, NOW, None, 2)
        .await
        .unwrap();
    let [candidate] = page.candidates.as_slice() else {
        panic!("the repaired parent's Workspace must be discoverable");
    };
    assert!(page.next.is_none());
    assert_eq!(candidate.id, child);
    let claimed = peer
        .claim_workspace_work_in(&peer_scope, candidate, NOW.into(), work_lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.work.lease.as_ref().unwrap().holder, "peer");
    peer.sandboxes
        .delete_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap();
    let mut stale = claimed.clone();
    stale.work.lease = None;
    store.defer_orphaned_workspace(&stale).await.unwrap();
    assert_eq!(
        store.get_workspace(&child.id).await.unwrap(),
        Some(claimed.clone())
    );
    store.defer_orphaned_workspace(&child).await.unwrap();
    assert_eq!(store.get_workspace(&child.id).await.unwrap(), Some(claimed));

    let filter = doc! {"_id": child.id.as_str()};
    let newer_lease = ActiveOpLease::successor(
        None,
        "fixture-replacement-workspace-prepare".into(),
        MajorOpKind::CreateWorkspace,
        "peer".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    let mut replacement_custody = workspace_document(&child).unwrap();
    replacement_custody.insert(
        "op_lease",
        mongodb::bson::serialize_to_bson(&newer_lease).unwrap(),
    );
    let mut newer = child.clone();
    newer.status = WorkspaceStatus::Removing;
    newer.work.step = WorkspaceWorkStep::Remove;
    for replacement in [replacement_custody, workspace_document(&newer).unwrap()] {
        peer.workspaces
            .replace_one(filter.clone(), replacement.clone())
            .await
            .unwrap();
        assert_eq!(
            store.defer_orphaned_workspace(&child).await,
            Ok(OrphanDeferral::Skipped)
        );
        assert_eq!(
            peer.workspaces.find_one(filter.clone()).await.unwrap(),
            Some(replacement)
        );
    }
    peer.workspaces.delete_one(filter).await.unwrap();
    store.defer_orphaned_workspace(&child).await.unwrap();
    assert_eq!(store.get_workspace(&child.id).await.unwrap(), None);
    assert_eq!(
        store
            .claim_workspace_work_in(&first_scope, candidate, NOW.into(), work_lease_deadline())
            .await
            .unwrap(),
        None
    );

    let replacement_parent = sandbox("sbx_orphan_replacement");
    let replacement = workspace(&replacement_parent, child.id.as_str(), "replacement");
    insert(&peer, &replacement).await;
    store.defer_orphaned_workspace(&child).await.unwrap();
    assert_eq!(
        store.get_workspace(&child.id).await.unwrap(),
        Some(replacement)
    );
    peer.workspaces
        .delete_one(doc! {"_id": child.id.as_str()})
        .await
        .unwrap();

    insert(&store, &child).await;
    let before = mongo_time(&store).await;
    store.defer_orphaned_workspace(&child).await.unwrap();
    let settled = assert_deferred(&store, &child, before).await;
    // A retry of the same uncertain update has the same preimage and cannot advance the schedule.
    peer.defer_orphaned_workspace(&child).await.unwrap();
    assert_eq!(store.get_workspace(&child.id).await.unwrap(), Some(settled));
    assert_eq!(
        peer.sandbox_events(&parent.id, 0, 10).await.unwrap(),
        original_events
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn orphan_workspace_sweep_preserves_parent_hold_and_propagates_corruption() {
    let (client, name) = database("orphan_parent_failures").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = seal_retiring_fixture(&store, sandbox("sbx_workspace_hold")).await;
    let archive = RetirementArchiveRequirement {
        format: 1,
        operation_id: uuid::Uuid::from_u128(1).to_string(),
        plan_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        exclusion_sha256: "c".repeat(64),
        verified: None,
    };
    archive.validate().unwrap();
    let updated = store.sandboxes.update_one(
        doc! {"_id": parent.id.as_str(), "status": "retiring"},
        doc! {"$set": {
            "record.lifecycle.retirement_archive": mongodb::bson::serialize_to_bson(&archive).unwrap()
        }},
    ).await.unwrap();
    assert_eq!(updated.modified_count, 1);
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(parent.lifecycle.retirement_archive, Some(archive));
    assert!(parent.retirement_archive_pending());
    let child = workspace(&parent, "wks_parent_hold", "held");
    insert(&store, &child).await;
    assert_eq!(
        store
            .claim_workspace_work(&child.id, "first", NOW.into(), work_lease_deadline())
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        store.get_workspace(&child.id).await.unwrap(),
        Some(child.clone())
    );

    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"document_schema_version": -1}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .claim_workspace_work(&child.id, "first", NOW.into(), work_lease_deadline())
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(store.get_workspace(&child.id).await.unwrap(), Some(child));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn orphan_workspace_deferral_does_not_repeat_after_uncertain_acknowledgement() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_orphan_ack_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let app = format!("cma-orphan-ack-{}", uuid::Uuid::new_v4().simple());
    options.app_name = Some(app.clone());
    options.retry_writes = Some(false);
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let peer = MongoSandboxStore::open(&admin, &name).await.unwrap();
    let parent = sandbox("sbx_orphan_ack");
    let child = workspace(&parent, "wks_orphan_ack", "orphan-ack");
    insert(&peer, &child).await;
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 1},
            "data": {
                "appName": app,
                "failCommands": ["update"],
                "writeConcernError": {"code": 64, "errmsg": "fixture acknowledgement withheld"},
            },
        })
        .await
        .unwrap();
    let now = SystemTime::now();
    let before = mongo_time(&peer).await;
    let result = store
        .claim_workspace_work(&child.id, "first", rfc3339_at(now), work_lease_deadline())
        .await;
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
    // An uncertain acknowledgement can arrive before the update becomes
    // majority-visible to another client.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let observed = peer.get_workspace(&child.id).await.unwrap().unwrap();
            if observed.revision > child.revision {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the ambiguous write must become majority-visible");
    let deferred = assert_deferred(&peer, &child, before).await;
    assert_eq!(
        peer.claim_workspace_work(
            &child.id,
            "peer",
            rfc3339_at(SystemTime::now()),
            work_lease_deadline()
        )
        .await
        .unwrap(),
        None
    );
    assert_eq!(peer.get_workspace(&child.id).await.unwrap(), Some(deferred));
    admin.database(&name).drop().await.unwrap();
}
