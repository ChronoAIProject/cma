use super::*;
use crate::store::sandbox_mongo::start_transaction;
use crate::store::sandbox_usage::checkpoint::{UsageCheckpointAuthority, UsageCheckpointOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxWorkerStore;
use layer2_core::sandbox::{SandboxHome, SandboxStatus};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn expired_forbidden_cannot_block_the_producer_after_takeover() {
    let fixture = Fixture::new(true).await;
    let stream = delivery::stream(&fixture, "delivery-takeover-owner").await;
    super::super::delivery::exercise_expired_forbidden(&fixture.capture(), &stream).await;
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn measured_claim_preserves_member_and_fences_prior_generation() {
    let fixture = Fixture::new(true).await;
    fixture.parent("measured-claim-owner").await;
    let capture = fixture
        .capture()
        .with_measured_member(Some("$fixture-member"));
    capture.discover_measured().await.unwrap();
    let keys = capture.next_measured_page().await.unwrap();
    let [key] = keys.as_slice() else {
        panic!("expected one measured stream");
    };
    assert!(matches!(
        capture.claim_measured("stream/666f726569676e/source").await,
        Err(layer2_core::sandbox::store::SandboxStoreError::Corrupt(_))
    ));
    let first = capture.claim_measured(key).await.unwrap().unwrap();
    let inventory = fixture.db.collection::<Document>(INVENTORY);
    let stream = doc! {"lease_generation":{"$exists":true}};
    let row = inventory.find_one(stream.clone()).await.unwrap().unwrap();
    assert_eq!(row.get_str("lease_holder").unwrap(), "$fixture-member");
    let first_generation = row.get_i64("lease_generation").unwrap();
    assert_eq!(first_generation, 1);

    capture.release_measured(&first).await.unwrap();
    let second = capture.claim_measured(key).await.unwrap().unwrap();
    let row = inventory.find_one(stream).await.unwrap().unwrap();
    assert_eq!(row.get_str("lease_holder").unwrap(), "$fixture-member");
    assert_eq!(
        row.get_i64("lease_generation").unwrap(),
        first_generation + 1
    );
    capture.release_measured(&first).await.unwrap();
    assert!(capture.claim_measured(key).await.unwrap().is_none());
    capture.release_measured(&second).await.unwrap();
    let third = capture.claim_measured(key).await.unwrap().unwrap();
    capture.exercise_malformed_measured_lease(key, &third).await;
    capture.release_measured(&third).await.unwrap();

    let offline = fixture.capture();
    let expired = doc! {"lease_generation":{"$exists":true}};
    for generation in [-1_i64, i64::MAX] {
        inventory
            .update_one(
                expired.clone(),
                doc! {"$set":{"lease_generation":generation}},
            )
            .await
            .unwrap();
        assert!(offline.claim_measured(key).await.unwrap().is_none());
        let row = inventory.find_one(expired.clone()).await.unwrap().unwrap();
        assert_eq!(row.get_i64("lease_generation").unwrap(), generation);
    }
    inventory
        .update_one(
            expired.clone(),
            doc! {"$set":{"lease_generation":i64::MAX - 1}},
        )
        .await
        .unwrap();
    let last = offline.claim_measured(key).await.unwrap().unwrap();
    let row = inventory.find_one(expired).await.unwrap().unwrap();
    assert_eq!(row.get_i64("lease_generation").unwrap(), i64::MAX);
    assert_eq!(row.get_str("lease_holder").unwrap(), "9223372036854775807");
    offline.release_measured(&last).await.unwrap();
    assert!(offline.claim_measured(key).await.unwrap().is_none());
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn superseded_usage_callback_preserves_cursor_and_emits_no_charge() {
    let fixture = Fixture::new(true).await;
    let parent = fixture.parent("usage-callback-owner").await;
    let resource = doc! {"_id":parent.id.as_str()};
    let lease = ActiveOpLease::successor(
        None,
        "usage-callback-operation".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    let successor_lease = lease.take_over("successor-member".into(), 5_000).unwrap();
    assert_eq!(lease.op_id, successor_lease.op_id);
    assert!(successor_lease.op_fence > lease.op_fence);
    let lease = mongodb::bson::serialize_to_document(&lease).unwrap();
    let successor_lease = mongodb::bson::serialize_to_document(&successor_lease).unwrap();
    let sandboxes = fixture.db.collection::<Document>("sandboxes");
    sandboxes
        .update_one(
            resource.clone(),
            doc! {"$set":{"runtime_generation":1_i64,"op_lease":&lease}},
        )
        .await
        .unwrap();
    let row = sandboxes.find_one(resource.clone()).await.unwrap().unwrap();
    let authority = UsageCheckpointAuthority::read(&row).unwrap();
    let mut replacement = parent.clone();
    replacement.revision += 1;
    replacement.updated_at = MINUTE.into();
    replacement.lifecycle.runtime_generation_high_water = 2;
    let runtime = replacement.runtime.as_mut().unwrap();
    runtime.runtime_id = "fixture-replacement-runtime".into();
    runtime.provision_generation = Some(2);
    fixture
        .store
        .save_sandbox(parent.revision, replacement)
        .await
        .unwrap();

    // Until the canonical Mongo envelope lands, fixtures supply its query fields.
    sandboxes
        .update_one(
            resource.clone(),
            doc! {"$set":{"runtime_generation":2_i64,"op_lease":&successor_lease}},
        )
        .await
        .unwrap();
    let states = fixture
        .db
        .collection::<Document>(crate::store::sandbox_usage::STATES);
    let before = states.find_one(resource.clone()).await.unwrap().unwrap();
    let events_before = fixture.count(crate::store::sandbox_usage::EVENTS).await;
    let captures_before = fixture.count(CAPTURES).await;
    assert_eq!(
        fixture
            .store
            .checkpoint_usage_at(parent.id.as_str(), TWO_MINUTES, true, &authority)
            .await
            .unwrap(),
        UsageCheckpointOutcome::Superseded
    );
    assert_eq!(
        states.find_one(resource.clone()).await.unwrap().unwrap(),
        before
    );
    assert_eq!(
        fixture.count(crate::store::sandbox_usage::EVENTS).await,
        events_before
    );
    assert_eq!(fixture.count(CAPTURES).await, captures_before);
    assert_eq!(fixture.count(OUTBOX).await, 0);
    let current = sandboxes.find_one(resource.clone()).await.unwrap().unwrap();
    assert_eq!(current.get_document("op_lease").unwrap(), &successor_lease);
    assert_eq!(current.get_i64("runtime_generation").unwrap(), 2);
    assert!(!current.contains_key("runtime_usage_write_guard"));

    let authority = UsageCheckpointAuthority::read(&current).unwrap();
    let outcome = fixture
        .store
        .checkpoint_usage_at(parent.id.as_str(), TWO_MINUTES, true, &authority)
        .await
        .unwrap();
    let UsageCheckpointOutcome::Recorded(event) = outcome else {
        panic!("expected committed usage event, got {outcome:?}");
    };
    assert_eq!(event.sandbox_id, parent.id);
    assert_eq!(event.source_seq, 1);
    assert_eq!(
        event.transaction_id(),
        source_id(&parent, events_before + 1)
    );
    let after = states.find_one(resource.clone()).await.unwrap().unwrap();
    assert_eq!(
        after.get_i64("revision").unwrap(),
        before.get_i64("revision").unwrap() + 1
    );
    assert_eq!(
        fixture.count(crate::store::sandbox_usage::EVENTS).await,
        events_before + 1
    );
    assert_eq!(fixture.count(CAPTURES).await, captures_before + 1);
    let current = sandboxes.find_one(resource.clone()).await.unwrap().unwrap();
    assert_eq!(
        fixture
            .store
            .checkpoint_usage_at(parent.id.as_str(), TWO_MINUTES, true, &authority)
            .await
            .unwrap(),
        UsageCheckpointOutcome::Unchanged
    );
    assert_eq!(
        sandboxes.find_one(resource).await.unwrap().unwrap(),
        current
    );
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn terminal_purge_retains_capture_and_late_projection_does_not_recreate_owner() {
    let fixture = Fixture::new(true).await;
    let mut parent = fixture.parent("deleted-owner").await;
    let sandboxes = fixture.db.collection::<Document>("sandboxes");
    let resource = doc! {"_id":parent.id.as_str()};
    sandboxes
        .update_one(resource.clone(), doc! {"$set":{"runtime_generation":1_i64}})
        .await
        .unwrap();
    let live = sandboxes.find_one(resource.clone()).await.unwrap().unwrap();
    let live_authority = UsageCheckpointAuthority::read(&live).unwrap();
    parent.revision += 1;
    parent.updated_at = MINUTE.into();
    parent.status = SandboxStatus::Retired;
    parent.runtime = None;
    parent.credential.delivered = false;
    parent.credential.current = None;
    parent.work = layer2_core::sandbox::SandboxWorkState::settled(MINUTE.into());
    parent.retired_at = Some(MINUTE.into());
    parent.purge_after = Some(MINUTE.into());
    fixture.store.save_sandbox(1, parent.clone()).await.unwrap();
    let retired = sandboxes.find_one(resource).await.unwrap().unwrap();
    assert_eq!(retired.get_i64("runtime_generation").unwrap(), 1);
    assert_eq!(
        fixture
            .store
            .checkpoint_usage_at(parent.id.as_str(), MINUTE, false, &live_authority)
            .await
            .unwrap(),
        UsageCheckpointOutcome::Superseded
    );
    let retired_authority = UsageCheckpointAuthority::read(&retired).unwrap();
    assert_eq!(
        fixture
            .store
            .checkpoint_usage_at(parent.id.as_str(), MINUTE, false, &retired_authority)
            .await
            .unwrap(),
        UsageCheckpointOutcome::Unchanged
    );
    fixture
        .store
        .purge_sandbox(&parent.id, parent.revision, MINUTE)
        .await
        .unwrap();
    assert_eq!(fixture.count("sandboxes").await, 0);
    let capture = fixture.capture();
    assert_eq!(fixture.count(CAPTURES).await, 2);
    for revision in 1..=2 {
        assert!(capture
            .project_one(&source_id(&parent, revision), now())
            .await
            .unwrap());
    }
    assert_eq!(fixture.count(EVIDENCE).await, 1);
    assert_eq!(fixture.count(OUTBOX).await, 3);
    assert_eq!(fixture.count("auth_subjects").await, 0);
    assert_eq!(fixture.count("sandboxes").await, 0);
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn producer_identity_change_refuses_without_advancing_source_or_capture() {
    let fixture = Fixture::new(true).await;
    let parent = fixture.parent("stable-owner").await;
    for change_namespace in [true, false] {
        let mut changed = config();
        if change_namespace {
            changed.namespace.push_str("-changed");
        } else {
            changed.owner_issuer.push_str("/changed");
        }
        let store = fixture
            .store
            .clone()
            .with_usage_capture(Some(changed))
            .await
            .unwrap();
        assert!(store
            .checkpoint_usage_one(parent.id.as_str(), MINUTE)
            .await
            .is_err());
        assert_eq!(fixture.count(CAPTURES).await, 1);
        assert_eq!(fixture.count(STREAMS).await, 1);
        assert_eq!(fixture.count(crate::store::sandbox_usage::EVENTS).await, 1);
    }
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn deletion_between_source_read_and_capture_cannot_commit_or_resurrect_parent() {
    let fixture = Fixture::new(true).await;
    let parent = fixture.parent("erased-owner").await;
    let mut session = fixture.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    fixture
        .db
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id":parent.id.as_str()})
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    fixture
        .db
        .collection::<Document>("sandboxes")
        .delete_one(doc! {"_id":parent.id.as_str()})
        .await
        .unwrap();
    assert!(crate::store::sandbox_usage::record(
        &fixture.store,
        &mut session,
        &parent,
        1,
        MINUTE,
        (1, 1),
        true
    )
    .await
    .is_err());
    let _ = session.abort_transaction().await;
    assert_eq!(fixture.count(CAPTURES).await, 1);
    assert_eq!(fixture.count(crate::store::sandbox_usage::EVENTS).await, 1);
    assert_eq!(fixture.count("sandboxes").await, 0);
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn outbox_failure_rolls_back_facts_sequence_and_projection_cursor() {
    let fixture = Fixture::new(true).await;
    let parent = fixture.parent("outside-rollout").await;
    let capture = fixture.capture();
    capture
        .project_one(&source_id(&parent, 1), now())
        .await
        .unwrap();
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    let id = source_id(&parent, 2);
    let before = fixture
        .db
        .collection::<Document>(CAPTURES)
        .find_one(doc! {"_id":&id})
        .await
        .unwrap()
        .unwrap();
    fixture.commands.lock().unwrap().clear();
    fixture.db.run_command(doc! {"collMod":OUTBOX,"validator":{"reject_new_event":true},"validationLevel":"strict"}).await.unwrap();
    assert!(capture.project_one(&id, now()).await.is_err());
    assert_eq!(fixture.count(EVIDENCE).await, 0);
    assert_eq!(fixture.count(OUTBOX).await, 2);
    assert_eq!(
        before,
        fixture
            .db
            .collection::<Document>(CAPTURES)
            .find_one(doc! {"_id":&id})
            .await
            .unwrap()
            .unwrap()
    );
    fixture
        .db
        .run_command(doc! {"collMod":OUTBOX,"validator":{}})
        .await
        .unwrap();
    assert!(capture.project_one(&id, now()).await.unwrap());
    assert_eq!(fixture.count(EVIDENCE).await, 1);
    assert_eq!(fixture.count(OUTBOX).await, 3);
    for collection in [EVIDENCE, OUTBOX] {
        let writes: Vec<_> = fixture
            .commands
            .lock()
            .unwrap()
            .iter()
            .filter(|command| command.get_str("insert").ok() == Some(collection))
            .map(|command| command.get_array("documents").unwrap()[0].clone())
            .collect();
        assert!(
            writes.len() >= 2,
            "expected a failed and a successful insert into {collection}"
        );
        assert!(writes.windows(2).all(|attempts| attempts[0] == attempts[1]));
    }
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn terminal_compute_stops_while_original_home_generation_and_disk_remain() {
    for runtime_generation in [Some(1), None] {
        terminal_retained_home(runtime_generation).await;
    }
}

async fn terminal_retained_home(runtime_generation: Option<u64>) {
    let fixture = Fixture::new(true).await;
    let mut parent = fixture
        .parent_with_generation("retained-home-owner", runtime_generation)
        .await;
    let (failed_at, checkpoint_at) = if runtime_generation.is_some() {
        (MINUTE, TWO_MINUTES)
    } else {
        (NOW, MINUTE)
    };
    let mut home = SandboxHome::reserve(
        &parent.id,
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
        storage_generation: "opaque-home-generation".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.revision = 2;
    fixture.store.save_sandbox(1, parent.clone()).await.unwrap();
    parent.revision = 3;
    parent.status = SandboxStatus::Failed;
    parent.failure = Some(layer2_core::sandbox::TypedFailure {
        class: "terminal_validation".into(),
        detail: "synthetic setup refusal".into(),
    });
    parent.updated_at = failed_at.into();
    fixture.store.save_sandbox(2, parent.clone()).await.unwrap();
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), checkpoint_at)
        .await
        .unwrap();
    let capture = fixture.capture();
    for revision in 1..=4 {
        assert!(capture
            .project_one(&source_id(&parent, revision), now())
            .await
            .unwrap());
    }
    let row = fixture
        .db
        .collection::<Document>(OUTBOX)
        .find_one(doc! {"source_id":source_id(&parent, 4)})
        .await
        .unwrap()
        .unwrap();
    let value: serde_json::Value =
        serde_json::from_slice(row.get_binary_generic("payload").unwrap()).unwrap();
    let fact = &value["facts"][0];
    assert_eq!(fact["quantities"]["sandbox_cpu_millis_seconds"], "0");
    assert_eq!(fact["quantities"]["sandbox_memory_mib_seconds"], "0");
    assert_eq!(fact["quantities"]["sandbox_disk_gib_seconds"], "600");
    assert_eq!(fact["audit_time"]["compute_uptime_ms"], "0");
    assert_eq!(fact["audit_time"]["retained_home_ms"], "60000");
    assert_eq!(
        fact["resource"]["runtime_id"],
        serde_json::json!(runtime_generation.map(|_| "runtime-fixture"))
    );
    assert_eq!(
        fact["resource"]["runtime_generation"],
        serde_json::json!(runtime_generation.map(|value| value.to_string()))
    );
    assert_eq!(
        fact["resource"]["home_generation"],
        "opaque-home-generation"
    );
    let retained = fixture
        .db
        .collection::<Document>(CAPTURES)
        .find_one(doc! {"_id":source_id(&parent, 4)})
        .await
        .unwrap()
        .unwrap();
    let source: records::Captured = records::decode(&retained).unwrap();
    assert_eq!(
        source.resource.runtime_id.as_deref(),
        Some("runtime-fixture")
    );
    assert_eq!(source.resource.runtime_generation, runtime_generation);
    assert_eq!(
        value["source_digest"],
        records::hash(&serde_json::to_vec(&source).unwrap())
    );
    assert_eq!(
        value["source_digest"],
        retained.get_str("source_digest").unwrap()
    );
    assert!(!capture
        .project_one(&source_id(&parent, 4), now() + 1)
        .await
        .unwrap());
    assert_eq!(
        Some(row),
        fixture
            .db
            .collection::<Document>(OUTBOX)
            .find_one(doc! {"source_id":source_id(&parent, 4)})
            .await
            .unwrap()
    );
    assert_eq!(fixture.wire_events().await.len(), 5);
    super::delivery_contract::recover_actual_events(&fixture).await;
    fixture.db.drop().await.unwrap();
}
