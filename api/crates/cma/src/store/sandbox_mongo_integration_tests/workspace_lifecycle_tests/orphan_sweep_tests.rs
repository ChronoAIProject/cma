use std::time::{Duration, SystemTime, UNIX_EPOCH};

use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::retirement_archive::RetirementArchiveRequirement;
use layer2_core::{rfc3339_at, seconds_from_rfc3339};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::SandboxAdapter;

use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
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

async fn insert(store: &MongoSandboxStore, child: &Workspace) {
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
    child
}

async fn mongo_time(store: &MongoSandboxStore) -> SystemTime {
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

async fn assert_deferred(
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
    insert(&peer_store, &healthy).await;
    let mut orphans = Vec::new();
    for index in 0..DISCOVERY_PAGE {
        let parent = if index == 0 { &missing } else { &wrong_owner };
        let child = removing(parent, &format!("wks_orphan_{index:02}"));
        insert(&peer_store, &child).await;
        orphans.push(child);
    }
    let now = SystemTime::now();
    assert_eq!(
        first_store
            .due_workspace_work(&rfc3339_at(now), DISCOVERY_PAGE)
            .await
            .unwrap(),
        orphans
            .iter()
            .map(|child| child.id.clone())
            .collect::<Vec<_>>()
    );
    let before = mongo_time(&peer_store).await;
    assert_eq!(first.run_due(now).await.unwrap(), 0);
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

    assert_eq!(peer.run_due(now).await.unwrap(), 1);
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
    assert_eq!(restarted.run_due(now).await.unwrap(), 0);
    assert!(backend.requests().await.is_empty());

    peer_store.create_sandbox(missing.clone()).await.unwrap();
    assert!(!restarted.run_one(&repaired.id, now).await.unwrap());
    assert!(restarted_store
        .due_workspace_work(&rfc3339_at(now), DISCOVERY_PAGE)
        .await
        .unwrap()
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
        .due_workspace_work(&rfc3339_at(now), DISCOVERY_PAGE)
        .await
        .unwrap()
        .contains(&repaired.id));
    let (first_result, peer_result) = tokio::join!(
        restarted.run_one(&repaired.id, now),
        peer.run_one(&repaired.id, now),
    );
    assert_ne!(first_result.unwrap(), peer_result.unwrap());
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
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (peer_client, _) = database("orphan_deferral_peer").await;
    let peer = MongoSandboxStore::open(&peer_client, &name).await.unwrap();
    let parent = sandbox("sbx_orphan_repaired");
    let child = workspace(&parent, "wks_repaired", "repaired");
    insert(&store, &child).await;
    peer.create_sandbox(parent.clone()).await.unwrap();
    let pinned = peer.sandboxes.update_one(
        doc! {"_id": parent.id.as_str()},
        doc! {"$set": {"shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str()))}},
    ).await.unwrap();
    assert_eq!(pinned.matched_count, 1);
    assert_eq!(
        store.defer_orphaned_workspace(&child).await,
        Ok(OrphanDeferral::ParentPresent)
    );
    assert_eq!(
        store.get_workspace(&child.id).await.unwrap(),
        Some(child.clone())
    );
    let claimed = peer
        .claim_workspace_work(&child.id, "peer", NOW.into(), work_lease_deadline())
        .await
        .unwrap()
        .unwrap();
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

    let mut newer = child.clone();
    newer
        .transition(WorkspaceStatus::Removing, NOW.into(), None)
        .unwrap();
    newer.work.reset_schedule(NOW.into());
    let filter = doc! {"_id": child.id.as_str()};
    peer.workspaces
        .replace_one(filter.clone(), workspace_document(&newer).unwrap())
        .await
        .unwrap();
    store.defer_orphaned_workspace(&child).await.unwrap();
    assert_eq!(store.get_workspace(&child.id).await.unwrap(), Some(newer));
    peer.workspaces.delete_one(filter).await.unwrap();
    store.defer_orphaned_workspace(&child).await.unwrap();
    assert_eq!(store.get_workspace(&child.id).await.unwrap(), None);
    assert_eq!(
        store
            .claim_workspace_work(&child.id, "first", NOW.into(), work_lease_deadline())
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
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn orphan_workspace_sweep_preserves_parent_hold_and_propagates_corruption() {
    let (client, name) = database("orphan_parent_failures").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = sandbox("sbx_workspace_hold");
    let lease = layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
        parent.operation_lease(),
        "orphan-parent-retire".into(),
        layer2_core::sandbox::lifecycle::MajorOpKind::RetireSandbox,
        "fixture".into(),
        (seconds_from_rfc3339(NOW).unwrap() * 1_000) as i64,
    )
    .unwrap();
    parent.begin_retirement(NOW.into(), lease).unwrap();
    parent.lifecycle.retirement_archive = Some(RetirementArchiveRequirement {
        format: 1,
        operation_id: uuid::Uuid::new_v4().to_string(),
        plan_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        exclusion_sha256: "c".repeat(64),
        verified: None,
    });
    let child = workspace(&parent, "wks_parent_hold", "held");
    store.create_sandbox(parent.clone()).await.unwrap();
    store
        .sandboxes
        .update_one(
            doc! { "_id": parent.id.as_str() },
            doc! { "$set": {
                "op_lease": mongodb::bson::serialize_to_bson(parent.operation_lease().unwrap()).unwrap(),
            }},
        )
        .await
        .unwrap();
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn orphan_workspace_recheck_uses_mongo_clock_when_manager_is_behind() {
    let (admin, name) = database("orphan_clock_skew").await;
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let observed = writes.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_str("update").ok() == Some(WORKSPACES) {
                observed.lock().unwrap().push(event.command);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let missing = sandbox("sbx_orphan_clock_skew");
    let child = workspace(&missing, "wks_orphan_clock_skew", "orphan-skew");
    insert(&store, &child).await;
    let before = mongo_time(&store).await;
    let skewed_now = rfc3339_at(before - Duration::from_secs(45));
    assert_eq!(
        store
            .claim_workspace_work(&child.id, "slow-manager", skewed_now, work_lease_deadline())
            .await
            .unwrap(),
        None
    );
    let deferred = assert_deferred(&store, &child, before).await;
    assert!(!store
        .due_workspace_work(&rfc3339_at(mongo_time(&store).await), 50)
        .await
        .unwrap()
        .contains(&child.id));
    assert!(store
        .due_workspace_work(&deferred.work.ready_at, 50)
        .await
        .unwrap()
        .contains(&child.id));

    // Wire proof covers local wall-clock skew as well as the skewed sweep timestamp.
    {
        let writes = writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        let update = writes[0].get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let fields = update.get_array("u").unwrap()[0]
            .as_document()
            .unwrap()
            .get_document("$set")
            .unwrap();
        let indexed_due = fields.get_document("work_ready_at").unwrap();
        assert_eq!(
            fields.get_document("record.work.ready_at").unwrap(),
            indexed_due
        );
        let expression = indexed_due
            .get_document("$dateToString")
            .unwrap()
            .get_document("date")
            .unwrap()
            .get_document("$dateAdd")
            .unwrap();
        assert_eq!(expression.get_str("startDate").unwrap(), "$$NOW");
        assert_eq!(expression.get_i64("amount").unwrap(), 30);
    }
    admin.database(&name).drop().await.unwrap();
}

/// Production scoped discovery for the child's shard, as `WorkspaceWorker::run_due_in` runs it.
async fn scoped_candidate(
    store: &MongoSandboxStore,
    child: &Workspace,
    now: &str,
) -> Option<ScopedCandidate<Workspace>> {
    let buckets = [layer2_core::sandbox_shard_id(child.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "scoped-member",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 0,
    };
    store
        .due_workspace_work_in(&scope, now, None, DISCOVERY_PAGE)
        .await
        .unwrap()
        .candidates
        .into_iter()
        .find(|candidate| candidate.id.id == child.id)
}

/// The production scoped claim entry used by `WorkspaceWorker::run_one_in`.
async fn scoped_claim(
    store: &MongoSandboxStore,
    candidate: &ScopedCandidate<Workspace>,
    now: &str,
) -> Option<Workspace> {
    let buckets = [candidate.shard_id];
    let scope = WorkScope {
        member_instance_id: "scoped-member",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: candidate.placement_revision,
    };
    store
        .claim_workspace_work_in(&scope, candidate, now.into(), work_lease_deadline())
        .await
        .unwrap()
}

fn millis(time: SystemTime) -> i64 {
    i64::try_from(time.duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap()
}

fn removal_lease(child: &Workspace, op: &str, admitted_ms: i64) -> Document {
    let lease = ActiveOpLease::successor(
        None,
        format!("workspace:{}:{op}", child.id),
        MajorOpKind::RemoveWorkspace,
        "workspace-admission".into(),
        admitted_ms,
    )
    .unwrap();
    mongodb::bson::serialize_to_document(&lease).unwrap()
}

/// Seed numbered RemoveWorkspace custody admitted at `admitted_ms`.
async fn seed_removal_custody(
    store: &MongoSandboxStore,
    child: &Workspace,
    admitted_ms: i64,
) -> Document {
    let lease = removal_lease(child, "remove", admitted_ms);
    let seeded = store
        .workspaces
        .update_one(
            doc! {"_id": child.id.as_str()},
            doc! {"$set": {"op_lease": lease.clone()}},
        )
        .await
        .unwrap();
    assert_eq!(seeded.modified_count, 1);
    lease
}

async fn op_lease(store: &MongoSandboxStore, child: &Workspace) -> Option<Document> {
    store
        .workspaces
        .find_one(doc! {"_id": child.id.as_str()})
        .await
        .unwrap()
        .unwrap()
        .get_document("op_lease")
        .ok()
        .cloned()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn scoped_orphan_claims_back_off_by_mongo_clock_under_exact_custody() {
    let (client, name) = database("orphan_scoped").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();

    // A due first Preparing Workspace whose Sandbox is missing, claimed by a
    // manager whose clock is 45 seconds behind Mongo.
    let missing = sandbox("sbx_scoped_orphan_missing");
    let initial = workspace(&missing, "wks_scoped_initial", "scoped-initial");
    insert(&store, &initial).await;
    let before = mongo_time(&store).await;
    let skewed = rfc3339_at(before - Duration::from_secs(45));
    let stale = scoped_candidate(&store, &initial, &skewed).await.unwrap();
    assert_eq!(scoped_claim(&store, &stale, &skewed).await, None);
    let deferred = assert_deferred(&store, &initial, before).await;
    // The stale candidate cannot defer again, and discovery waits for the Mongo deadline.
    let now = rfc3339_at(mongo_time(&store).await);
    assert_eq!(scoped_claim(&store, &stale, &now).await, None);
    assert_eq!(
        store.get_workspace(&initial.id).await.unwrap(),
        Some(deferred.clone())
    );
    assert!(scoped_candidate(&store, &initial, &now).await.is_none());
    assert!(scoped_candidate(&store, &initial, &deferred.work.ready_at)
        .await
        .is_some());

    // Numbered removal custody under a wrong-owner parent backs off and keeps
    // its exact expired lease.
    let parent = sandbox("sbx_scoped_orphan_foreign");
    let mut foreign = parent.clone();
    foreign.owner = SubjectId("other-owner".into());
    store.create_sandbox(foreign).await.unwrap();
    let removal = removing(&parent, "wks_scoped_removal");
    insert(&store, &removal).await;
    let expired_ms = millis(mongo_time(&store).await) - 3_600_000;
    let expired = seed_removal_custody(&store, &removal, expired_ms).await;
    let candidate = scoped_candidate(&store, &removal, &now).await.unwrap();
    let before = mongo_time(&store).await;
    assert_eq!(scoped_claim(&store, &candidate, &now).await, None);
    assert_deferred(&store, &removal, before).await;
    assert_eq!(op_lease(&store, &removal).await, Some(expired));

    // Live numbered custody is never deferred.
    let live_child = removing(&parent, "wks_scoped_live");
    insert(&store, &live_child).await;
    let live = seed_removal_custody(&store, &live_child, millis(mongo_time(&store).await)).await;
    let candidate = scoped_candidate(&store, &live_child, &now).await.unwrap();
    assert_eq!(scoped_claim(&store, &candidate, &now).await, None);
    assert_eq!(
        store.get_workspace(&live_child.id).await.unwrap(),
        Some(live_child.clone())
    );
    assert_eq!(op_lease(&store, &live_child).await, Some(live));

    // The deferral compares the exact captured lease, including its absence.
    let replaced = removing(&parent, "wks_scoped_replaced");
    insert(&store, &replaced).await;
    let current = seed_removal_custody(&store, &replaced, expired_ms).await;
    let other = removal_lease(&replaced, "other", expired_ms);
    for observed in [None, Some(&other)] {
        assert_eq!(
            store
                .defer_orphaned_workspace_operation(&replaced, observed)
                .await,
            Ok(OrphanDeferral::Skipped)
        );
        assert_eq!(
            store.get_workspace(&replaced.id).await.unwrap(),
            Some(replaced.clone())
        );
    }
    let before = mongo_time(&store).await;
    store
        .defer_orphaned_workspace_operation(&replaced, Some(&current))
        .await
        .unwrap();
    assert_deferred(&store, &replaced, before).await;
    client.database(&name).drop().await.unwrap();
}
