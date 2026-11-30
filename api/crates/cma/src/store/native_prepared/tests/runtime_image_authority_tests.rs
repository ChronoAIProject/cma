use super::*;
use crate::store::{runtime_image_backfill, work_schema};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn runtime_image_authority_and_claim_roll_back_together_on_failed_commit() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!("cma_image_claim_{}", uuid::Uuid::new_v4().simple());
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let client = mongodb::Client::with_options(options).unwrap();
    let plan = plan();
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap()
        .with_managed_runtime_version(plan.warm.runtime_version.clone());
    store.runtime_image_authority_enabled = true;
    store.reconcile_native_prepared_target(Some(&plan), 1, NOW).await.unwrap();
    let ready = publish_ready(&store).await;
    let request = admission(&store, &plan, "owner", "failed-commit").await;
    let admin = client.database("admin");
    admin.run_command(doc! {
        "configureFailPoint": "failCommand", "mode": {"times": 1},
        "data": {"failCommands": ["commitTransaction"], "appName": &name, "errorCode": 2},
    }).await.unwrap();
    let refused = admit_at(&store, request.clone(), NOW).await;
    admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"}).await.unwrap();
    assert!(refused.is_err());
    assert!(store.get_sandbox(&ready.payload.id).await.unwrap().is_none());
    assert_eq!(store.native_prepared_record(&ready.payload.id).await.unwrap(), Some(ready.clone()));
    let database = client.database(&name);
    assert!(database.collection::<Document>(work_schema::floor::COLLECTION)
        .find_one(doc! {"protocol": "runtime-image-authority-v1"}).await.unwrap().is_none());

    let SandboxAdmissionResult::Created(owned) = admit_at(&store, request, NOW).await.unwrap() else {
        panic!("expected a fresh assignment after failed commit");
    };
    assert_eq!(owned.id, ready.payload.id);
    assert_eq!(owned.runtime_image_authority().unwrap().image(), plan.warm.runtime_version);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn runtime_image_backfill_is_transactional_and_repeatable() {
    let (client, name, store) = database().await;
    let plan = plan();
    store.reconcile_native_prepared_target(Some(&plan), 1, NOW).await.unwrap();
    publish_ready(&store).await;
    let request = admission(&store, &plan, "owner", "backfill").await;
    let SandboxAdmissionResult::Created(legacy) = admit_at(&store, request, NOW).await.unwrap() else {
        panic!("expected a new legacy Sandbox");
    };
    let database = client.database(&name);
    let id = legacy.id.as_str();
    assert!(legacy.runtime_image_authority().is_none());
    assert_eq!(runtime_image_backfill::apply(&database, id, 1).await.unwrap(), "missing_evidence");
    let mut active = legacy.clone();
    active.status = SandboxStatus::Active;
    active.credential = crate::store::agent_access_fixtures::sandbox("active").credential;
    active.work.schedule(SandboxWorkStep::WaitForCredentialRotation, NOW.into());
    active.revision += 1;
    store.save_sandbox(legacy.revision, active.clone()).await.unwrap();
    assert!(runtime_image_backfill::apply(&database, id, 1).await.is_err());

    let (first, second) = tokio::join!(
        runtime_image_backfill::apply(&database, id, active.revision),
        runtime_image_backfill::apply(&database, id, active.revision),
    );
    assert_eq!([first, second].into_iter().filter(|outcome| *outcome == Ok("recorded")).count(), 1);
    assert_eq!(runtime_image_backfill::apply(&database, id, active.revision).await.unwrap(), "already_recorded");
    let persisted = store.get_sandbox(&legacy.id).await.unwrap().unwrap();
    assert_eq!(persisted.revision, active.revision + 1);
    assert_eq!(persisted.runtime_image_authority().unwrap().image(), plan.warm.runtime_version);
    assert_eq!(persisted.lifecycle.home, active.lifecycle.home);
    assert_eq!(persisted.runtime, active.runtime);
    assert_eq!(persisted.work, active.work);
    assert!(matches!(store.save_sandbox(active.revision, active.clone()).await, Err(SandboxStoreError::Conflict)));

    let floors = database.collection::<Document>(work_schema::floor::COLLECTION);
    let floor = doc! {"protocol": "runtime-image-authority-v1"};
    let marker = floors.find_one(floor.clone()).await.unwrap().unwrap();
    floors.delete_one(floor).await.unwrap();
    assert!(work_schema::floor::verify(&database).await.is_err());
    floors.insert_one(marker).await.unwrap();
    store.sandboxes.delete_one(doc! {"_id": id}).await.unwrap();
    // The old startup predicate continues to reject this database after the
    // protected Sandbox has been removed.
    let unsupported = floors.find_one(doc! {
        "document_schema_version": 3_i64,
        "_id":{"$nin":["ordinary-work-writer-floor-v1", "runtime-migration-writer-floor-v1",
            "runtime-image-origin-writer-floor-v1", "managed-machine-origin-writer-floor-v1"]},
    }).await.unwrap().unwrap();
    assert_eq!(unsupported.get_str("protocol").unwrap(), "runtime-image-authority-v1");
    client.database(&name).drop().await.unwrap();
}
