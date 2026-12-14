use super::*;
use layer2_core::released_runtime::{
    CandidateState, PromotionEvidence, ReleasedLane, ReleasedLaneRecord,
};

#[cfg(feature = "qualification-hooks")]
#[path = "released_runtimes/operator_promotion_tests.rs"]
mod operator_promotion;

fn image(digit: char) -> String {
    format!(
        "registry.example/runtime@sha256:{}",
        digit.to_string().repeat(64)
    )
}

async fn lanes() -> (mongodb::Client, String, MongoReleasedRuntimes) {
    let (client, name, _) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let lanes = MongoReleasedRuntimes::open(&client.database(&name), "deployment-a");
    (client, name, lanes)
}

fn ready(record: &ReleasedLaneRecord, digit: char, observation: &str) -> ReleasedLaneRecord {
    let observed = record
        .observe(image(digit), observation.into(), "t")
        .unwrap();
    observed.settle(observation, CandidateState::Ready).unwrap()
}

fn evidence(record: &ReleasedLaneRecord, digit: char, observation: &str) -> PromotionEvidence {
    PromotionEvidence {
        image: image(digit),
        observation_id: observation.into(),
        lane_revision: record.revision,
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn release_quarantine_preserves_unreadable_authority_and_refuses_pins() {
    use layer3_adapter::{PinnedReleasedRuntime, ReleasedRuntimeSource};
    use mongodb::bson::{doc, Document};

    let (client, name, lanes) = lanes().await;
    let database = client.database(&name);
    let rows = database.collection::<Document>(COLLECTION);
    let broken = doc! {"_id": lanes.id(ReleasedLane::Machine), "record": "invalid"};
    rows.insert_one(&broken).await.unwrap();
    let pin = PinnedReleasedRuntime::new(image('a'), Some(image('b'))).snapshot();
    let agent = ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image('c'), "t0").unwrap();
    lanes.bootstrap(agent.clone()).await.unwrap();

    for required in [false, true] {
        let source = StoreReleasedRuntime::open(&database, "deployment-a", pin.clone(), required)
            .await
            .unwrap()
            .unwrap();
        assert!(source.is_quarantined());
        assert!(source.require_current(&pin).is_err());
        assert!(source.refresh().await.is_err());
        assert_eq!(
            source.lanes.load(ReleasedLane::Agent).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            rows.find_one(doc! {"_id": lanes.id(ReleasedLane::Machine)})
                .await
                .unwrap(),
            Some(broken.clone())
        );
    }
    rows.delete_one(doc! {"_id": lanes.id(ReleasedLane::Machine)})
        .await
        .unwrap();
    let repaired = StoreReleasedRuntime::open(&database, "deployment-a", pin, true)
        .await
        .unwrap()
        .unwrap();
    assert!(!repaired.is_quarantined());
    assert_eq!(repaired.snapshot().agent, agent.active.image);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bootstrap_is_once_and_writes_are_compare_and_swap() {
    let (client, name, lanes) = lanes().await;
    let first = ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image('a'), "t0").unwrap();
    let second = ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image('b'), "t1").unwrap();
    assert_eq!(lanes.bootstrap(first.clone()).await.unwrap(), first);
    // A later bootstrap from another pin never replaces the recorded release.
    assert_eq!(lanes.bootstrap(second).await.unwrap(), first);
    let enabled = first.enable_following().unwrap();
    lanes.replace(&first, enabled.clone(), None).await.unwrap();
    // A writer still holding the superseded record is refused.
    let stale = first.enable_following().unwrap();
    assert!(matches!(
        lanes.replace(&first, stale, None).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        lanes.load(ReleasedLane::Agent).await.unwrap().unwrap(),
        enabled
    );
    // Lanes are independent.
    assert!(lanes.load(ReleasedLane::Machine).await.unwrap().is_none());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn admission_fence_commits_only_while_its_release_is_active() {
    let (client, name, lanes) = lanes().await;
    let mut record = ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image('a'), "t0").unwrap();
    lanes.bootstrap(record.clone()).await.unwrap();
    let enabled = record.enable_following().unwrap();
    lanes.replace(&record, enabled.clone(), None).await.unwrap();
    record = enabled;
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let fence = lanes
        .fence_admission(ReleasedLane::Agent, &image('a'), 1, &mut session)
        .await;
    assert_eq!(fence.unwrap(), LaneFence::Active);
    session.commit_transaction().await.unwrap();

    let prepared = ready(&record, 'b', "obs-b");
    lanes
        .replace(&record, prepared.clone(), None)
        .await
        .unwrap();
    let (promoted, transition) = prepared
        .promote(&evidence(&prepared, 'b', "obs-b"), "t2")
        .unwrap();
    commit_promotion(&client, &lanes, &prepared, promoted, transition.clone()).await;
    // An admission captured against A before the promotion now conflicts.
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let fence = lanes
        .fence_admission(ReleasedLane::Agent, &image('a'), 1, &mut session)
        .await;
    assert_eq!(fence.unwrap(), LaneFence::Moved);
    session.abort_transaction().await.unwrap();
    let loaded = lanes.load(ReleasedLane::Agent).await.unwrap().unwrap();
    assert_eq!(loaded.active.image, image('b'));
    assert_eq!(loaded.admissions, 1);
    assert!(lanes.committed(&transition).await.unwrap());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn committed_transition_survives_later_promotions() {
    let (client, name, lanes) = lanes().await;
    let mut record = ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image('0'), "t0").unwrap();
    lanes.bootstrap(record.clone()).await.unwrap();
    let enabled = record.enable_following().unwrap();
    lanes.replace(&record, enabled.clone(), None).await.unwrap();
    record = enabled;
    let mut transitions = Vec::new();
    for (index, digit) in "123456789abcdef0123".chars().enumerate() {
        let observation = format!("obs-{index}");
        let prepared = ready(&record, digit, &observation);
        lanes
            .replace(&record, prepared.clone(), None)
            .await
            .unwrap();
        let (promoted, transition) = prepared
            .promote(&evidence(&prepared, digit, &observation), "t")
            .unwrap();
        commit_promotion(
            &client,
            &lanes,
            &prepared,
            promoted.clone(),
            transition.clone(),
        )
        .await;
        transitions.push(transition);
        record = promoted;
    }
    for transition in transitions {
        assert!(lanes.committed(&transition).await.unwrap());
    }
    client.database(&name).drop().await.unwrap();
}

async fn commit_promotion(
    client: &mongodb::Client,
    lanes: &MongoReleasedRuntimes,
    current: &ReleasedLaneRecord,
    next: ReleasedLaneRecord,
    transition: ReleasedTransition,
) {
    let mut session = client.start_session().await.unwrap();
    super::super::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    lanes
        .record_promotion(current, next, transition, &mut session)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn expired_boot_cannot_authorize_another_provider_effect() {
    let (client, name, lanes) = lanes().await;
    let writer = BootWriter {
        incarnation: uuid::Uuid::new_v4(),
        pod_uid: uuid::Uuid::new_v4(),
        build_digest: format!("sha256:{}", "a".repeat(64)),
    };
    lanes.publish_boot(&writer).await.unwrap();
    lanes.protect_boot_effect(&writer).await.unwrap();
    let database = client.database(&name);
    let roster = database.collection::<mongodb::bson::Document>(COLLECTION);
    let mut fields = doc! {};
    fields.insert(
        format!("writers.{}.expires_at", writer.incarnation),
        mongodb::bson::DateTime::from_millis(0),
    );
    roster
        .update_one(doc! {"_id":"deployment-a:writers"}, doc! {"$set": fields})
        .await
        .unwrap();
    assert!(matches!(
        lanes.protect_boot_effect(&writer).await,
        Err(SandboxStoreError::Conflict)
    ));
    lanes.remove_writer(&writer).await.unwrap();
    let held = roster
        .find_one(doc! {"_id":"deployment-a:writers"})
        .await
        .unwrap()
        .unwrap();
    assert!(held
        .get_document("writers")
        .unwrap()
        .contains_key(writer.incarnation.to_string()));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn release_authority_floor_refuses_fallback_even_when_lane_is_unreadable() {
    let (client, name, _) = lanes().await;
    let database = client.database(&name);
    let pin = layer3_adapter::PinnedReleasedRuntime::new(image('a'), None);
    use layer3_adapter::ReleasedRuntimeSource;
    assert!(
        StoreReleasedRuntime::open(&database, "deployment-a", pin.snapshot(), false)
            .await
            .unwrap()
            .is_none()
    );
    database
        .collection::<mongodb::bson::Document>(
            super::super::legacy_schema::NATIVE_WARM_POOL_TARGETS,
        )
        .insert_one(
            doc! {"plan": {"deployment": "deployment-a"}, "durable_release_authority": true},
        )
        .await
        .unwrap();
    assert!(
        StoreReleasedRuntime::open(&database, "deployment-a", pin.snapshot(), false)
            .await
            .is_err()
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn compatible_first_claim_preserves_its_legacy_dispatch_pin_after_worker_loss() {
    use layer2_core::sandbox::store::SandboxStore;

    let (client, name, store) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let database = client.database(&name);
    let mut compatible = store.with_managed_runtime_version(image('a'));
    compatible.released_lanes = Some(MongoReleasedRuntimes::open(&database, "deployment-a"));
    let sandbox = admit_initial_dispatch(&compatible, "sbx_legacy_dispatch").await;

    let successor = compatible.with_managed_runtime_version(image('b'));
    let resumed = take_over_dispatch(&successor, &sandbox).await;
    assert_eq!(
        successor
            .reserve_initial_runtime_image(&resumed, 1, &image('b'))
            .await
            .unwrap(),
        image('a')
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn release_gate_blocks_unresolved_numbered_dispatches() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use mongodb::bson::{serialize_to_document, Document};

    let (client, name, lanes) = lanes().await;
    let database = client.database(&name);
    let sandboxes = database.collection::<Document>("sandboxes");
    let id = "dispatch-fixture";
    let mut lease = ActiveOpLease::successor(
        None,
        "fixture-provision".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-owner".into(),
        1_000,
    )
    .unwrap();
    let untouched = doc! {"_id": id, "status": "provisioning", "record": {}};
    let mut executing = untouched.clone();
    executing.insert("op_lease", serialize_to_document(&lease).unwrap());
    lease.phase = OpExecPhase::FencingRollback;
    let mut rollback = executing.clone();
    rollback.insert("op_lease", serialize_to_document(&lease).unwrap());
    let mut pinned = executing.clone();
    pinned.insert(
        "initial_runtime_dispatch",
        doc! {"generation": 1_i64, "image": image('a')},
    );
    let mut bound = executing.clone();
    bound.insert(
        "record",
        doc! {"runtime": {"runtime_id": "fixture-runtime"}},
    );
    let mut native = executing.clone();
    native.insert("record", doc! {"lifecycle": {"home": {"native_pool": {}}}});
    let mut custom = executing.clone();
    custom.insert(
        "record",
        doc! {"profile": {"content": {"runtime_image": image('b')}}},
    );
    let mut terminal = executing.clone();
    terminal.insert("status", "failed");
    let mut unrelated = untouched.clone();
    lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    lease.phase = OpExecPhase::Executing;
    unrelated.insert("op_lease", serialize_to_document(&lease).unwrap());

    for (label, row, blocks) in [
        ("executing", executing, true),
        ("fencing rollback", rollback, true),
        ("pinned", pinned, false),
        ("bound", bound, false),
        ("native pool", native, false),
        ("custom image", custom, false),
        ("terminal", terminal, false),
        ("no operation", untouched, false),
        ("different operation", unrelated, false),
    ] {
        sandboxes
            .replace_one(doc! {"_id": id}, row)
            .upsert(true)
            .await
            .unwrap();
        // Both controller paths use this read inside the release transaction.
        let mut session = lanes.session().await.unwrap();
        assert_eq!(
            lanes
                .unresolved_legacy_dispatches(&mut session)
                .await
                .unwrap(),
            blocks,
            "{label}"
        );
        session.abort_transaction().await.unwrap();
    }
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_legacy_warm_runtime_binds_the_reserved_replacement_generation() {
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::RuntimeBinding;

    let (client, name, mut writer) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let database = client.database(&name);
    writer.released_lanes = Some(MongoReleasedRuntimes::open(&database, "deployment-a"));
    let writer = writer.with_managed_runtime_version(image('a'));
    let mut warm = admit_initial_dispatch(&writer, "sbx_lost_legacy_warm").await;
    let expected = warm.revision;
    warm.runtime = Some(RuntimeBinding {
        runtime_id: "fixture-warm-runtime".into(),
        runtime_version: image('a'),
        boot_id: None,
        provision_generation: Some(1),
        bound_at: warm.updated_at.clone(),
    });
    warm.lifecycle.runtime_generation_high_water = 1;
    warm.revision += 1;
    writer.save_sandbox(expected, warm.clone()).await.unwrap();

    let expected = warm.revision;
    warm.runtime = None;
    warm.lifecycle.runtime_generation_high_water = 2;
    warm.revision += 1;
    writer.save_sandbox(expected, warm.clone()).await.unwrap();

    let restarted = writer.with_managed_runtime_version(image('b'));
    let successor = take_over_dispatch(&restarted, &warm).await;
    assert_eq!(
        restarted
            .reserve_initial_runtime_image(&successor, 2, &image('b'))
            .await
            .unwrap(),
        image('a')
    );
    assert!(matches!(
        restarted
            .reserve_initial_runtime_image(&successor, 1, &image('b'))
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    database.drop().await.unwrap();
}

async fn admit_initial_dispatch(
    store: &crate::store::MongoSandboxStore,
    id: &str,
) -> layer2_core::sandbox::Sandbox {
    use crate::store::sandbox_admission::atomic_create::{
        create_admission_context, insert_create_with_guard,
    };
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::{SandboxCredentialSource, SandboxOrigin};

    store.install_sandbox_admission_routing_fixture().unwrap();
    let now = mongodb::bson::DateTime::now();
    let mut sandbox =
        crate::store::sandbox_admission_mongo_integration_tests::sandbox(id, "dispatch-fixture");
    sandbox.origin = SandboxOrigin::Manual;
    sandbox.credential.source = SandboxCredentialSource::Provided {
        key_sha256: "c".repeat(64),
    };
    let ctx = create_admission_context(store, &sandbox, false, None, now).unwrap();
    let document = crate::store::sandboxes::sandbox_document(&sandbox, 0).unwrap();
    let mut session = store.client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    insert_create_with_guard(
        store,
        &mut session,
        &sandbox,
        &ctx,
        document,
        None,
        now.timestamp_millis(),
    )
    .await
    .unwrap_or_else(|_| panic!("numbered dispatch admission must commit"));
    session.commit_transaction().await.unwrap();
    store.get_sandbox(&sandbox.id).await.unwrap().unwrap()
}

async fn take_over_dispatch(
    store: &crate::store::MongoSandboxStore,
    sandbox: &layer2_core::sandbox::Sandbox,
) -> layer2_core::sandbox::Sandbox {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use layer2_core::sandbox::store::SandboxStore;

    let result = store
        .sandboxes
        .update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$set": {"op_lease.lease_until_ms": mongodb::bson::DateTime::now().timestamp_millis()}},
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
    let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
    let previous = store
        .read_admitted_sandbox_operation(&sandbox.id, shard)
        .await
        .unwrap()
        .unwrap();
    let successor = store
        .sandbox_phases("provisioning")
        .claim_expired_operation(&previous, "successor", previous.owner_epoch + 1)
        .await
        .unwrap();
    let Confirmed::Applied(successor) = successor else {
        panic!("successor must acquire expired dispatch custody");
    };
    assert_eq!(successor.lease.op_id, previous.lease.op_id);
    assert_eq!(successor.lease.op_fence, previous.lease.op_fence + 1);
    assert_eq!(
        successor.lease.deadline_at_ms,
        previous.lease.deadline_at_ms
    );
    store.get_sandbox(&sandbox.id).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_refresh_signals_change_waiters_only_when_the_published_release_moves() {
    use layer3_adapter::{PinnedReleasedRuntime, ReleasedRuntimeSource};
    use std::time::Duration;

    let (client, name, lanes) = lanes().await;
    let database = client.database(&name);
    let record = ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image('a'), "t0").unwrap();
    lanes.bootstrap(record.clone()).await.unwrap();
    let pin = PinnedReleasedRuntime::new(image('a'), None).snapshot();
    let source = StoreReleasedRuntime::open(&database, "deployment-a", pin, true)
        .await
        .unwrap()
        .unwrap();
    let changed = source.changed();
    // Registered before any refresh, as the lane controller arms before its pass.
    let armed = changed.notified();
    tokio::pin!(armed);
    armed.as_mut().enable();

    // The durable release did not move: nothing is signalled.
    source.refresh().await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(50), armed.as_mut())
            .await
            .is_err()
    );

    // Another member promotes a new agent release; this member's next refresh signals it.
    let enabled = record.enable_following().unwrap();
    lanes.replace(&record, enabled.clone(), None).await.unwrap();
    let prepared = ready(&enabled, 'b', "obs-b");
    lanes
        .replace(&enabled, prepared.clone(), None)
        .await
        .unwrap();
    let (promoted, transition) = prepared
        .promote(&evidence(&prepared, 'b', "obs-b"), "t")
        .unwrap();
    commit_promotion(&client, &lanes, &prepared, promoted, transition).await;
    assert_eq!(source.refresh().await.unwrap().agent, image('b'));
    assert!(tokio::time::timeout(Duration::from_millis(50), armed)
        .await
        .is_ok());
    database.drop().await.unwrap();
}
