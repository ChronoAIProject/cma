use super::*;

pub(super) mod races;
mod regressions;
mod scale;
use crate::store::sandbox_usage::checkpoint_schema;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
use mongodb::{
    bson::DateTime, event::command::CommandEvent, options::ClientOptions, Client, Database,
};

async fn fixture() -> (Database, MongoSandboxStore, String) {
    checkpoint_fixture(false, None).await
}

async fn checkpoint_fixture(
    capture: bool,
    observer: Option<mongodb::event::EventHandler<CommandEvent>>,
) -> (Database, MongoSandboxStore, String) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = observer;
    let client = Client::with_options(options).unwrap();
    let name = format!("cma_usage_lease_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    checkpoint_schema::declare(&database).await.unwrap();
    let store = if capture {
        use crate::config::UsageCaptureConfig;
        use crate::store::sandbox_usage_export::schema;

        for _ in 0..schema::MAX_STEPS {
            if !schema::apply_next(&database).await.unwrap() {
                break;
            }
        }
        store
            .with_usage_capture(Some(UsageCaptureConfig {
                namespace: "fixture-checkpoint-race".into(),
                owner_issuer: "https://issuer.example.invalid".into(),
                completeness_enabled: false,
                live_checkpoint_seconds: 120,
            }))
            .await
            .unwrap()
    } else {
        store
    };
    let mut parent = crate::store::sandbox_mongo_integration_tests::sandbox("usage-lease-fixture");
    parent.runtime = Some(layer2_core::sandbox::RuntimeBinding {
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-image".into(),
        bound_at: parent.created_at.clone(),
        boot_id: None,
        provision_generation: None,
    });
    store.create_sandbox(parent.clone()).await.unwrap();
    store
        .append_sandbox_event(
            &parent.id,
            parent.created_at.clone(),
            SandboxEventKind::Created,
        )
        .await
        .unwrap();
    (database, store, parent.id.to_string())
}

async fn authority(store: &MongoSandboxStore, id: &str) -> UsageCheckpointAuthority {
    let row = store
        .sandboxes
        .find_one(doc! {"_id":id})
        .await
        .unwrap()
        .unwrap();
    UsageCheckpointAuthority::read(&row).unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_usage_checkpoint_ten_replicas_share_due_time() {
    let (database, store, id) = fixture().await;
    let holders: Vec<_> = (0..10).map(|n| format!("member-{n}")).collect();
    let claims = futures_util::future::join_all(
        holders
            .iter()
            .map(|holder| CheckpointLease::claim(&store, &id, holder, 120)),
    )
    .await;
    let mut leases: Vec<_> = claims
        .into_iter()
        .filter_map(|claim| claim.unwrap())
        .collect();
    assert_eq!(leases.len(), 1);
    let lease = leases.pop().unwrap();
    assert!(matches!(
        store
            .checkpoint_claimed(&authority(&store, &id).await, &lease, 120)
            .await
            .unwrap(),
        UsageCheckpointOutcome::Recorded(_)
    ));
    let row = checkpoint_lease::collection(&store)
        .find_one(doc! {"_id":&id})
        .await
        .unwrap()
        .unwrap();
    let last = row
        .get_datetime("last_checkpoint_at")
        .unwrap()
        .timestamp_millis();
    let due = row.get_datetime("next_due_at").unwrap().timestamp_millis();
    assert_eq!(due - last, 120_000);
    for holder in &holders {
        assert!(CheckpointLease::claim(&store, &id, holder, 120)
            .await
            .unwrap()
            .is_none());
    }
    let parent = store
        .sandboxes
        .find_one(doc! {"_id":&id})
        .await
        .unwrap()
        .unwrap();
    // A one-time initialization fence plus one periodic checkpoint.
    assert_eq!(parent.get_i64("runtime_usage_write_guard").unwrap(), 2);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_usage_checkpoint_stale_lease_cannot_append_evidence() {
    let (database, store, id) = fixture().await;
    let old = CheckpointLease::claim(&store, &id, "same-member", 120)
        .await
        .unwrap()
        .unwrap();
    let captured = authority(&store, &id).await;
    let before = store
        .sandbox_usage_events
        .count_documents(doc! {"sandbox_id":&id})
        .await
        .unwrap();
    let leases = checkpoint_lease::collection(&store);
    leases
        .update_one(
            doc! {"_id":&id},
            doc! {"$set":{"lease_until":DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    let successor = CheckpointLease::claim(&store, &id, "same-member", 120)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        store.checkpoint_claimed(&captured, &old, 120).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(old.renew(&store).await.is_err());
    assert_eq!(
        store
            .sandbox_usage_events
            .count_documents(doc! {"sandbox_id":&id})
            .await
            .unwrap(),
        before
    );
    assert!(matches!(
        store
            .checkpoint_claimed(&captured, &successor, 120)
            .await
            .unwrap(),
        UsageCheckpointOutcome::Recorded(_)
    ));
    assert_eq!(
        store
            .sandbox_usage_events
            .count_documents(doc! {"sandbox_id":&id})
            .await
            .unwrap(),
        before + 1
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_usage_checkpoint_lane_change_supersedes_captured_authority() {
    let (database, store, id) = fixture().await;
    let captured = authority(&store, &id).await;
    let lease = CheckpointLease::claim(&store, &id, "member", 120)
        .await
        .unwrap()
        .unwrap();
    // Change the indexed status only to exercise the early authority fence;
    // a superseded checkpoint must never decode or meter this snapshot.
    store
        .sandboxes
        .update_one(doc! {"_id":&id}, doc! {"$set":{"status":"paused"}})
        .await
        .unwrap();
    let before = store
        .sandbox_usage_events
        .count_documents(doc! {"sandbox_id":&id})
        .await
        .unwrap();
    assert_eq!(
        store
            .checkpoint_claimed(&captured, &lease, 120)
            .await
            .unwrap(),
        UsageCheckpointOutcome::Superseded
    );
    assert_eq!(
        store
            .sandbox_usage_events
            .count_documents(doc! {"sandbox_id":&id})
            .await
            .unwrap(),
        before
    );
    assert!(CheckpointLease::claim(&store, &id, "other", 300)
        .await
        .unwrap()
        .is_none());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_usage_checkpoint_index_excludes_retired_inventory() {
    let (database, store, _) = fixture().await;
    let rows = (0..500).map(
        |n| doc! {"_id":format!("retired-fixture-{n:04}"),"status":"retired","owner":"fixture","retired_at":"2026-09-05T00:00:00Z"},
    );
    store.sandboxes.insert_many(rows).await.unwrap();
    let reply = database
        .run_command(doc! {"explain":{
            "find":"sandboxes","filter":{"status":"active","_id":{"$gt":""}},
            "sort":{"_id":1},"limit":100,"hint":"sandboxes_maintenance_page"
        },"verbosity":"executionStats"})
        .await
        .unwrap();
    let stats = reply.get_document("executionStats").unwrap();
    let keys = stats
        .get_i32("totalKeysExamined")
        .map(i64::from)
        .or_else(|_| stats.get_i64("totalKeysExamined"))
        .unwrap();
    assert!(keys <= 100, "retired inventory must not be scanned");
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_usage_checkpoint_malformed_lease_refuses_authority() {
    let (database, store, id) = fixture().await;
    let original = CheckpointLease::claim(&store, &id, "member", 120)
        .await
        .unwrap()
        .unwrap();
    let leases = checkpoint_lease::collection(&store);
    leases
        .update_one(
            doc! {"_id":&id},
            doc! {"$set":{"holder":["member"],"lease_until":DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert!(CheckpointLease::claim(&store, &id, "other", 120)
        .await
        .is_err());
    assert!(original.renew(&store).await.is_err());
    assert!(store
        .checkpoint_claimed(&authority(&store, &id).await, &original, 120)
        .await
        .is_err());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_usage_checkpoint_terminal_audit_retains_unreleased_home_and_gap() {
    use layer2_core::sandbox::{SandboxHome, SandboxWorkState};
    use layer2_core::SandboxId;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    let (database, store, id) = fixture().await;
    let resource = SandboxId(id.clone());
    let mut parent = store.get_sandbox(&resource).await.unwrap().unwrap();
    let mut home = SandboxHome::reserve(
        &resource,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-home".into(),
            capacity_gib: 10,
            template_name: "fixture-seed".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-volume".into(),
        storage_generation: "fixture-home-generation".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.runtime = None;
    parent.status = SandboxStatus::Retired;
    parent.credential.delivered = false;
    parent.credential.current = None;
    parent.work = SandboxWorkState::settled(parent.updated_at.clone());
    parent.retired_at = Some(parent.updated_at.clone());
    parent.purge_after = Some(parent.updated_at.clone());
    parent.revision += 1;
    // The normal serializer rejects a retired, unreleased home. Produce
    // the legacy row by changing just that persisted field after encoding.
    parent.lifecycle.home.as_mut().unwrap().released = true;
    let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
    // Reproduce a preexisting terminal parent whose old writer did not
    // capture the final transition. No retirement effect is invoked.
    // Modify the encoded BSON itself to avoid conflicting parent/child update paths.
    fields
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("lifecycle")
        .unwrap()
        .get_document_mut("home")
        .unwrap()
        .insert("released", false);
    store
        .sandboxes
        .update_one(doc! {"_id":&id}, doc! {"$set":fields})
        .await
        .unwrap();
    store
        .sandboxes
        .insert_one(doc! {
            "_id":"a-malformed-terminal", "status":"retired", "owner":"fixture",
        })
        .await
        .unwrap();
    super::super::checkpoint_finalization::recover(&store, "member")
        .await
        .unwrap();
    let row = store
        .sandbox_usage
        .find_one(doc! {"_id":&id})
        .await
        .unwrap()
        .unwrap();
    assert!(row.get_bool("usage_finalization_pending").unwrap());
    let usage = read_state(&row).unwrap();
    assert_eq!(usage.allocation.disk_gib, 10);
    assert!(!usage.allocation.running);
    assert!(!usage.complete_lifecycle);
    let audit = database.collection::<Document>(checkpoint_schema::AUDIT);
    let hold = doc! {"_id": format!("hold:{id}")};
    let original_hold = audit.find_one(hold.clone()).await.unwrap().unwrap();
    assert!(audit
        .find_one(doc! {"_id":"hold:a-malformed-terminal"})
        .await
        .unwrap()
        .is_some());
    assert!(audit
        .find_one(doc! {"_id":"terminal-audit-v1"})
        .await
        .unwrap()
        .unwrap()
        .get_bool("complete")
        .unwrap());
    // An explicit release record ends the retained allocation and clears
    // the pending marker. The prior gap remains durable in the audit.
    let mut tx = store.client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    parent.revision += 1;
    let release_at = layer2_core::rfc3339_at(
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(usage.last_observed_at + 10),
    );
    parent.updated_at = release_at.clone();
    let fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
    assert_eq!(
        store
            .sandboxes
            .update_one(
                doc! {"_id":&id,"revision":parent.revision as i64-1},
                doc! {"$set":fields}
            )
            .session(&mut tx)
            .await
            .unwrap()
            .matched_count,
        1
    );
    assert!(record(
        &store,
        &mut tx,
        &parent,
        usage.source_seq,
        &release_at,
        (usage.source_seq, usage.source_revision),
        UsageObservation::Lifecycle,
    )
    .await
    .is_ok());
    assert_eq!(
        store
            .sandbox_usage
            .find_one(doc! {"_id": &id})
            .await
            .unwrap(),
        Some(row),
    );
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    let released = store
        .sandbox_usage
        .find_one(doc! {"_id":&id})
        .await
        .unwrap()
        .unwrap();
    assert!(!released.contains_key("usage_finalization_pending"));
    let released = read_state(&released).unwrap();
    assert_eq!(released.allocation.disk_gib, 0);
    assert_eq!(
        released.totals.disk_gib_seconds - usage.totals.disk_gib_seconds,
        100
    );
    let event = store
        .sandbox_usage_events
        .find_one(doc! {"sandbox_id": &id, "revision": released.revision as i64})
        .await
        .unwrap()
        .unwrap();
    let event = read_event(&event).unwrap();
    assert_eq!(event.started_at, usage.last_observed_at);
    assert_eq!(event.ended_at, usage.last_observed_at + 10);
    assert_eq!(event.quantity.uptime_seconds, 0);
    assert_eq!(event.quantity.disk_gib_seconds, 100);
    assert_eq!(audit.find_one(hold).await.unwrap(), Some(original_hold));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_usage_checkpoint_missing_parent_does_not_create_lease() {
    let (database, store, _) = fixture().await;
    let id = "missing-fixture";
    assert!(CheckpointLease::claim(&store, id, "fixture", 120)
        .await
        .unwrap()
        .is_none());
    assert!(checkpoint_lease::collection(&store)
        .find_one(doc! {"_id":id})
        .await
        .unwrap()
        .is_none());
    database.drop().await.unwrap();
}
