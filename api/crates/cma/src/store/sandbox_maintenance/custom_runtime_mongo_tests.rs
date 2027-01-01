use super::*;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::IMAGE_UPDATE_READS;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    runtime_migration_now_ms, RuntimeMigrationAdmissionBasis, RuntimeMigrationClearance,
    SandboxCustomRuntimeMigrationAdmission,
};
use layer2_core::sandbox::{
    RuntimeMigrationIdentity, SandboxCustomRuntimeMigration, SandboxCustomRuntimeOrigin,
};
use mongodb::bson::Document;

#[path = "custom_runtime_mongo_tests/credit_standing.rs"]
mod credit_standing;

struct ConfiguredAuthority(layer2_core::sandbox::RuntimeMigrationPolicy);

#[async_trait::async_trait]
impl layer2_core::sandbox::RuntimeMigrationAuthority for ConfiguredAuthority {
    fn policy(&self) -> &layer2_core::sandbox::RuntimeMigrationPolicy {
        &self.0
    }
    async fn resolve(
        &self,
        _: &SandboxId,
    ) -> Result<layer2_core::sandbox::RuntimeMigrationAuthorityEntry, SandboxStoreError> {
        panic!("store admission and exact replay must not reload the bundle")
    }
}

fn install_policy(store: &mut MongoSandboxStore, request: &SandboxCustomRuntimeMigrationAdmission) {
    store.runtime_migration_authority = Some(std::sync::Arc::new(ConfiguredAuthority(
        layer2_core::sandbox::RuntimeMigrationPolicy {
            schema_version: 1,
            policy_id: request.basis.policy_id.clone(),
            deployment_id: "local-mongo-fixture".into(),
            scoped_sandboxes: vec![request.sandbox_id().clone()],
            targets: vec![layer2_core::sandbox::RuntimeMigrationTarget {
                repository: "registry.example/runtime".into(),
                image: request.migration.target_image.clone(),
            }],
            qualified_sources: vec![],
        },
    )));
}

fn image(digit: char) -> String {
    format!(
        "registry.example/runtime@sha256:{}",
        digit.to_string().repeat(64)
    )
}

async fn insert_paused(store: &MongoSandboxStore, id: &str) -> Sandbox {
    store.install_sandbox_admission_routing_fixture().unwrap();
    let mut value = active_sandbox(id);
    value.lifecycle.home = Some(Box::new(
        crate::store::sandbox_unpublished_recovery::mongo_integration_tests::home(&value.id),
    ));
    value.profile.content.runtime_image = Some(image('a'));
    value.profile.digest = layer2_core::profiles::content_digest(&value.profile.content).unwrap();
    let binding = value.runtime.as_mut().unwrap();
    binding.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    binding.runtime_version = image('a');
    binding.boot_id = Some("b".repeat(32));
    let pause = ActiveOpLease::successor(
        value.operation_lease(),
        "migration-fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "migration-fixture".into(),
        i64::try_from(layer2_core::seconds_from_rfc3339(IDLE_AT).unwrap()).unwrap() * 1000,
    )
    .unwrap();
    value
        .begin_pause(IDLE_AT.into(), None, pause.clone())
        .unwrap();
    value
        .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, IDLE_AT.into())
        .unwrap();
    assert_eq!(value.status, SandboxStatus::Paused);
    assert_eq!(value.operation_lease(), Some(&pause));
    value.revision = 1;
    value.validate().unwrap();
    let mut row = crate::store::sandboxes::sandbox_document(&value, 0).unwrap();
    // This retained member already had a receiver owner before it was paused.
    row.insert("owner_epoch", 1_i64);
    row.insert(
        "op_lease",
        mongodb::bson::serialize_to_document(&pause).unwrap(),
    );
    store.sandboxes.insert_one(row).await.unwrap();
    assert_eq!(
        store.get_sandbox(&value.id).await.unwrap(),
        Some(value.clone())
    );
    value
}

fn admission(value: &Sandbox) -> SandboxCustomRuntimeMigrationAdmission {
    let now = runtime_migration_now_ms().unwrap();
    let migration = SandboxCustomRuntimeMigration {
        request_key: "first-migration".into(),
        expected_revision: value.revision,
        expected_image: image('a'),
        target_image: image('b'),
        origin: SandboxCustomRuntimeOrigin::capture(value).unwrap(),
    };
    SandboxCustomRuntimeMigrationAdmission {
        migration,
        expected_current_revision: value.revision,
        restart_failed: false,
        basis: RuntimeMigrationAdmissionBasis {
            authority_id: "approved-migration".into(),
            policy_id: "qualified-fixture".into(),
            request_key: "first-migration".into(),
            identity: RuntimeMigrationIdentity::capture(value).unwrap(),
            authority_issued_at_ms: now,
            authority_expires_at_ms: now + 30_000,
            approved_target: image('b'),
            source_runtime: value.retained_runtime_binding().cloned(),
            clearance: RuntimeMigrationClearance::Paused,
            admitted_at: layer2_core::now_rfc3339(),
            previous_request_keys: Vec::new(),
            earlier_admissions: Vec::new(),
        },
    }
}

async fn assert_revive_first_leg(
    store: &MongoSandboxStore,
    original: &Sandbox,
    admitted: &Sandbox,
    target: &str,
) -> OperationContext {
    assert_eq!(admitted.revision, original.revision + 1);
    assert_eq!(admitted.status, SandboxStatus::Reviving);
    assert_eq!(admitted.profile, original.profile);
    assert_eq!(admitted.lifecycle.home, original.lifecycle.home);
    assert_eq!(
        admitted.retained_runtime_binding(),
        original.retained_runtime_binding()
    );
    assert!(admitted.runtime.is_none());
    assert_eq!(admitted.pending_followup_update(), Some(target));
    assert!(admitted.admitted_runtime_update_target().is_none());
    let revive = store
        .read_admitted_sandbox_operation(
            &original.id,
            layer2_core::sandbox_shard_id(original.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted.in_flight_operation(), Some(&revive.lease));
    assert_eq!(revive.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(revive.lease.phase, OpExecPhase::Executing);
    assert_eq!(
        revive.lease.op_fence,
        original.operation_lease().unwrap().op_fence + 1
    );
    revive
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn custom_migration_mongo_is_atomic_and_retains_writer_floor_and_exact_replay() {
    let (client, name, mut store) = database().await;
    let key = crate::store::sandbox_mongo_integration_tests::encryption_key();
    crate::store::MongoSandboxCredentialStore::open(&client, &name, "migration-fixture", &key)
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    crate::store::work_schema::floor::retain(&store, &mut session)
        .await
        .unwrap();
    crate::store::turn_timeouts::floor::retain(&store, &mut session)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();

    store.runtime_migration_enabled = true;
    let original = insert_paused(&store, "sbx_custom_atomic").await;
    let request = admission(&original);
    // Even the typed store port cannot admit without the installed policy.
    assert!(store
        .admit_custom_runtime_migration(request.clone())
        .await
        .is_err());
    install_policy(&mut store, &request);
    let mut unqualified = request.clone();
    unqualified.basis.policy_id = "uninstalled-policy".into();
    assert!(store
        .admit_custom_runtime_migration(unqualified)
        .await
        .is_err());
    let mut expired = request.clone();
    expired.basis.authority_expires_at_ms = expired.basis.authority_issued_at_ms - 1;
    assert!(store.admit_custom_runtime_migration(expired).await.is_err());
    assert_eq!(
        store.get_sandbox(&original.id).await.unwrap(),
        Some(original.clone())
    );
    let admitted = store
        .admit_custom_runtime_migration(request.clone())
        .await
        .unwrap();
    let target = request.migration.target_image.as_str();
    let revive = assert_revive_first_leg(&store, &original, &admitted, target).await;
    let row = store
        .sandboxes
        .find_one(doc! {"_id":original.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 5);
    let intent = row.get_document("op_image_update_intent").unwrap();
    assert_eq!(
        intent.get_str("original_image").unwrap(),
        request.migration.expected_image
    );
    assert_eq!(intent.get_str("target_image").unwrap(), target);
    assert_eq!(intent.get_str("first_leg_id").unwrap(), revive.lease.op_id);
    assert_eq!(
        intent.get_i64("first_leg_fence").unwrap(),
        i64::try_from(revive.lease.originating_fence()).unwrap()
    );
    assert!(!row.contains_key("op_image_update_target"));
    // A running old reader/CAS writer cannot overwrite a v5 aggregate.
    let old = store
        .sandboxes
        .update_one(
            doc! {"_id":original.id.as_str(),"document_schema_version":{"$in":[1_i64,3_i64,4_i64]}},
            doc! {"$unset":{"record.lifecycle.custom_runtime":""}},
        )
        .await
        .unwrap();
    assert_eq!(old.matched_count, 0);
    let floors = client
        .database(&name)
        .collection::<Document>("sandbox_credentials");
    assert!(floors
        .find_one(doc! {"_id":"runtime-migration-writer-floor-v1","document_schema_version":3_i64})
        .await
        .unwrap()
        .is_some());
    // Previous startup floor rejects an extra v3 sentinel even after all v5
    // aggregate rows are removed. Compatible readers accept it with writes off.
    assert!(floors
        .find_one(
            doc! {"document_schema_version":3_i64,"_id":{"$ne":"ordinary-work-writer-floor-v1"}}
        )
        .await
        .unwrap()
        .is_some());
    store.runtime_migration_enabled = false;
    store.runtime_migration_authority = None;
    assert_eq!(
        store
            .admit_custom_runtime_migration(request.clone())
            .await
            .unwrap(),
        admitted
    );
    let mut changed = request.clone();
    changed.basis.approved_target = image('c');
    assert!(store.admit_custom_runtime_migration(changed).await.is_err());
    let mut stripped = admitted.clone();
    stripped.revision += 1;
    stripped.lifecycle.custom_runtime = None;
    assert!(store
        .save_sandbox(admitted.revision, stripped)
        .await
        .is_err());
    assert_eq!(
        store
            .sandbox_events(&original.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    MongoSandboxStore::open(&client, &name).await.unwrap();
    crate::store::MongoSandboxCredentialStore::open(&client, &name, "migration-fixture", &key)
        .await
        .unwrap();
    assert_eq!(floors.count_documents(doc! {}).await.unwrap(), 3);

    let source = original.retained_runtime_binding().unwrap();
    let runtime = layer3_adapter::RuntimeHandle::new(source.runtime_id.clone());
    let home = &admitted.retained_home_recovery().unwrap().home_identity;
    let observation: layer3_adapter::RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": original.id.as_str(),
        "generation": revive.runtime_generation,
        "home_identity": home,
        "boot_id": "c".repeat(32),
        "installation_ready": true,
        "credential_ready": true,
        "restore_pending": false,
        "agent_processes": 0,
    }))
    .unwrap();
    let active = store
        .publish_original_image_fixture(&revive, &admitted, &runtime, &observation)
        .await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(
        active.runtime.as_ref().unwrap().runtime_version,
        source.runtime_version
    );
    assert_eq!(active.lifecycle.home, original.lifecycle.home);
    assert_eq!(active.pending_followup_update(), Some(target));
    let update = store
        .admit_image_update_followup_fixture(&active, &revive)
        .await;
    let (rotating, update_target) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &update)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(rotating.admitted_runtime_update_target(), Some(target));
    assert_eq!(rotating.lifecycle.home, original.lifecycle.home);
    assert_eq!(update_target.target_image, target);
    assert_eq!(
        update_target.original.runtime_version,
        source.runtime_version
    );
    assert_ne!(update.lease.op_id, revive.lease.op_id);
    assert_eq!(update.lease.op_fence, revive.lease.op_fence + 1);
    assert_eq!(
        store.admit_custom_runtime_migration(request).await.unwrap(),
        rotating
    );
    store
        .sandboxes
        .delete_one(doc! {"_id":original.id.as_str()})
        .await
        .unwrap();
    crate::store::work_schema::floor::verify(&client.database(&name))
        .await
        .unwrap();
    assert!(floors
        .find_one(doc! {"_id":"runtime-migration-writer-floor-v1"})
        .await
        .unwrap()
        .is_some());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn custom_migration_mongo_conflicts_with_parent_change_after_snapshot() {
    let (client, name, mut store) = database().await;
    store.runtime_migration_enabled = true;
    let original = insert_paused(&store, "sbx_custom_conflict").await;
    let request = admission(&original);
    install_policy(&mut store, &request);
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    store
        .sandboxes
        .find_one(doc! {"_id":original.id.as_str()})
        .session(&mut session)
        .await
        .unwrap();
    store
        .set_sandbox_always_on(original.id.clone(), original.revision, true)
        .await
        .unwrap();
    let result = transaction::apply(
        &store,
        &MaintenanceRequest::Custom(Box::new(request)),
        &mut session,
    )
    .await;
    assert!(matches!(result, Err(ApplyError::Driver(error)) if is_transient(&error)));
    let _ = session.abort_transaction().await;
    let actual = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(actual.status, SandboxStatus::Paused);
    assert!(actual.lifecycle.custom_runtime.is_none());
    assert!(client
        .database(&name)
        .collection::<Document>("sandbox_credentials")
        .find_one(doc! {"_id":"runtime-migration-writer-floor-v1"})
        .await
        .unwrap()
        .is_none());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn custom_migration_mongo_unknown_commit_reconciles_one_admission() {
    let uri =
        std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("local failpoint replica set");
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let app_name = format!("cma-custom-migration-{suffix}");
    let name = format!("cma_custom_migration_{suffix}");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app_name.clone());
    let client = Client::with_options(options).unwrap();
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.runtime_migration_enabled = true;
    let original = insert_paused(&store, "sbx_custom_unknown").await;
    let request = admission(&original);
    install_policy(&mut store, &request);
    admin.database("admin").run_command(doc! {"configureFailPoint":"failCommand","mode":{"times":5_i32},"data":{
        "failCommands":["commitTransaction"],"appName":&app_name,"writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"injected ambiguous custom migration commit"}
    }}).await.unwrap();
    let result = store.admit_custom_runtime_migration(request.clone()).await;
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    let admitted = result.unwrap();
    assert_revive_first_leg(
        &store,
        &original,
        &admitted,
        &request.migration.target_image,
    )
    .await;
    store.runtime_migration_enabled = false;
    assert_eq!(
        store.admit_custom_runtime_migration(request).await.unwrap(),
        admitted
    );
    assert_eq!(
        store
            .sandbox_events(&original.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn paused_custom_admission_requires_settled_controls_and_valid_expired_desktop_evidence() {
    let (client, name, mut store) = database().await;
    store.runtime_migration_enabled = true;
    let original = insert_paused(&store, "sbx_custom_activity_guard").await;
    let request = admission(&original);
    install_policy(&mut store, &request);
    store
        .sandbox_controls
        .insert_one(
            doc! {"_id": "fixture-control", "sandbox_id": original.id.as_str(), "queued": true},
        )
        .await
        .unwrap();
    assert!(matches!(
        store.admit_custom_runtime_migration(request.clone()).await,
        Err(SandboxStoreError::Conflict)
    ));
    store
        .sandbox_controls
        .update_one(
            doc! {"_id": "fixture-control"},
            doc! {"$set": {"queued": false}},
        )
        .await
        .unwrap();
    let expiry = std::time::SystemTime::now() - std::time::Duration::from_secs(90);
    let displayed = layer2_core::rfc3339_at(expiry);
    let expires_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(&displayed).unwrap()).unwrap() * 1000;
    store
        .sandbox_sessions
        .insert_one(doc! {
            "_id": "fixture-desktop", "sandbox_id": original.id.as_str(),
            "document_schema_version": crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
            "lease_expires_at": displayed.as_str(),
            "runtime_id": "fixture-runtime", "boot_id": mongodb::bson::Bson::Null, "epoch": 1_i64,
            "issued_at_ms": expires_ms - 10_000, "expires_at_ms": expires_ms + 1000,
        })
        .await
        .unwrap();
    assert!(matches!(
        store.admit_custom_runtime_migration(request.clone()).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        store.get_sandbox(&original.id).await.unwrap(),
        Some(original.clone())
    );
    store
        .sandbox_sessions
        .update_one(
            doc! {"_id": "fixture-desktop"},
            doc! {"$set": {"expires_at_ms": expires_ms}},
        )
        .await
        .unwrap();
    let target = request.migration.target_image.clone();
    let admitted = store.admit_custom_runtime_migration(request).await.unwrap();
    assert_revive_first_leg(&store, &original, &admitted, &target).await;
    client.database(&name).drop().await.unwrap();
}
