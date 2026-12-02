use layer2_core::sandbox::store::{
    PageRequest, SandboxStore, SandboxStoreError, SandboxWorkerStore, WorkAuthorityProtocol,
};
use layer2_core::sandbox::{SandboxAdminQuery, SandboxAdminStore};
use mongodb::bson::{doc, Document};

use super::database;
use crate::store::{
    runtime_routing::MongoRuntimeRouting,
    sandbox_mongo::{
        commit_transaction, start_transaction, CommitOutcome, MongoSandboxStore, SANDBOXES,
    },
    sandbox_mongo_integration_tests::sandbox,
    sandbox_quarantine::{self, FIELD},
    sandboxes::{read_sandbox, sandbox_document},
    work_schema,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB replica set"]
async fn startup_quarantines_the_v3_machine_origin_and_serves_healthy_sandboxes() {
    let (client, name) = database().await;
    let db = client.database(&name);
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    work_schema::floor::retain(&store, &mut session)
        .await
        .unwrap();
    work_schema::floor::retain_managed_machine_origin(&store, &mut session)
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let broken = sandbox("sbx_a_broken");
    let mut healthy = sandbox("sbx_b_healthy");
    healthy.name = "healthy".into();
    store.create_sandbox(healthy.clone()).await.unwrap();
    let rows = db.collection::<Document>(SANDBOXES);
    let mut raw = sandbox_document(&broken, 0).unwrap();
    raw.insert("status", "paused");
    raw.insert("document_schema_version", work_schema::RENEWED_VERSION);
    let aggregate = raw.get_document_mut("record").unwrap();
    aggregate.insert("status", "paused");
    aggregate
        .get_document_mut("lifecycle")
        .unwrap()
        .insert("runtime_image_origin", "managed_machine");
    aggregate
        .get_document_mut("work")
        .unwrap()
        .insert("authority_protocol", "renewed_v1");
    assert!(
        matches!(read_sandbox(&raw), Err(SandboxStoreError::Corrupt(reason))
        if reason == "runtime image origin disagrees with ordinary-work envelope")
    );
    rows.insert_one(raw.clone()).await.unwrap();

    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let routes = db.collection::<Document>("runtime_backend_routes");
    let query = doc! {"_id":broken.id.as_str()};
    let mut marker = None;
    for _ in 0..2 {
        MongoRuntimeRouting::open(&db, "fixture", false)
            .await
            .unwrap();
        let mut stored = rows.find_one(query.clone()).await.unwrap().unwrap();
        let detected = stored.remove(FIELD).expect("durable quarantine marker");
        if let Some(previous) = marker.replace(detected.clone()) {
            assert_eq!(previous, detected);
        }
        assert_eq!(stored, raw);
        assert_eq!(
            routes
                .count_documents(doc! {"sandbox_id": broken.id.as_str()})
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            routes
                .count_documents(doc! {"sandbox_id": healthy.id.as_str()})
                .await
                .unwrap(),
            1
        );
    }
    let page = PageRequest::new(1, None).unwrap();
    assert_eq!(
        store
            .list_sandboxes(&healthy.owner, &page)
            .await
            .unwrap()
            .items,
        [healthy.clone()]
    );
    let admin = store
        .list_admin_sandboxes(&SandboxAdminQuery {
            page,
            owner: Some(healthy.owner.clone()),
            status: None,
            runtime_version: None,
            always_on: None,
        })
        .await
        .unwrap();
    assert_eq!(admin.items.len(), 1);
    assert_eq!(admin.items[0].id, healthy.id);
    assert!(matches!(store.get_sandbox(&broken.id).await,
        Err(SandboxStoreError::Corrupt(reason)) if reason == "retained Sandbox is quarantined"));
    assert_eq!(
        store
            .due_sandbox_work(&healthy.work.ready_at, 1)
            .await
            .unwrap(),
        [healthy.id]
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB replica set"]
async fn quarantine_rechecks_numeric_type_after_a_repair() {
    let (client, name) = database().await;
    let db = client.database(&name);
    let rows = db.collection::<Document>(SANDBOXES);
    let mut healthy = sandbox("sbx_repaired");
    healthy.work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
    let mut repaired = sandbox_document(&healthy, 0).unwrap();
    repaired.insert("document_schema_version", 3_i32);
    assert_eq!(read_sandbox(&repaired).unwrap(), healthy);
    let mut stale = repaired.clone();
    stale.insert("document_schema_version", 3.0_f64);
    assert!(
        matches!(read_sandbox(&stale), Err(SandboxStoreError::Corrupt(reason))
        if reason == "unsupported ordinary-work envelope")
    );
    rows.insert_one(stale.clone()).await.unwrap();
    let identity = doc! {"_id": healthy.id.as_str()};
    rows.update_one(
        identity.clone(),
        doc! {"$set": {"document_schema_version": 3_i32}},
    )
    .await
    .unwrap();

    assert_eq!(
        sandbox_quarantine::retained(&rows, stale).await.unwrap(),
        Some(healthy)
    );
    assert_eq!(rows.find_one(identity).await.unwrap().unwrap(), repaired);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB replica set"]
async fn lease_replacement_retains_the_machine_origin_envelope() {
    let (client, name) = database().await;
    let db = client.database(&name);
    let rows = db.collection::<Document>(SANDBOXES);
    rows.insert_one(doc! {"_id":"previous","document_schema_version":work_schema::RENEWED_VERSION})
        .await
        .unwrap();
    let updated = doc! {
        "document_schema_version": work_schema::MANAGED_MACHINE_ORIGIN_VERSION,
        "record": {"lifecycle": {"runtime_image_origin":"managed_machine"}, "work":{}},
    };
    rows.update_one(
        doc! {"_id":"previous"},
        crate::store::work_lease_update::replacement(updated),
    )
    .await
    .unwrap();
    let row = rows
        .find_one(doc! {"_id":"previous"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_i64("document_schema_version").unwrap(),
        work_schema::MANAGED_MACHINE_ORIGIN_VERSION
    );
    assert!(work_schema::read::<Document>(&row).is_ok());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_keeps_schema_and_authority_checks() {
    use crate::store::{schema, settings_defaults::InitialSettings};
    use layer2_core::sandbox::store::{ReconciliationSandbox, SandboxReconciliationStore};

    let (client, name) = database().await;
    let db = client.database(&name);
    let strict = MongoSandboxStore::open(&client, &name).await.unwrap();
    let rows = db.collection::<Document>(SANDBOXES);
    let broken = sandbox("sbx_a_broken");
    let mut raw = sandbox_document(&broken, 0).unwrap();
    raw.insert("record", "malformed");
    rows.insert_one(raw.clone()).await.unwrap();
    let mut healthy = sandbox("sbx_b_healthy");
    healthy.name = "healthy".into();
    strict.create_sandbox(healthy.clone()).await.unwrap();
    let mut last = sandbox("sbx_c_healthy");
    last.name = "last".into();
    strict.create_sandbox(last.clone()).await.unwrap();
    let first = PageRequest::new(1, None).unwrap();
    assert!(strict.sandbox_runtime_authority(&first).await.is_err());
    let contained = MongoSandboxStore::open_with_schema(
        &client,
        &name,
        crate::store::checkpoint_storage::test_storage(&name),
        &mut schema::StartupObserver::new(Default::default()),
        InitialSettings::default(),
        true,
    )
    .await
    .unwrap();
    let page = contained.sandbox_runtime_authority(&first).await.unwrap();
    assert_eq!(page.items[0].id, healthy.id);
    assert_eq!(page.next.as_deref(), Some(healthy.id.as_str()));
    let page = contained
        .sandbox_runtime_authority(&PageRequest::new(1, page.next).unwrap())
        .await
        .unwrap();
    assert_eq!(page.items[0].id, last.id);
    assert!(page.next.is_none());
    assert!(matches!(
        contained.reconciliation_sandbox(&broken.id).await.unwrap(),
        ReconciliationSandbox::Quarantined
    ));
    let key = doc! {"_id":broken.id.as_str()};
    let mut quarantined = rows.find_one(key.clone()).await.unwrap().unwrap();
    assert!(quarantined.remove(FIELD).is_some());
    assert_eq!(quarantined, raw);
    rows.update_one(key, doc! {"$set":{"document_schema_version":99_i64}})
        .await
        .unwrap();
    assert!(
        schema::refuse_unknown_versions_with_quarantine(&db, &[SANDBOXES], true)
            .await
            .is_ok()
    );
    assert!(schema::refuse_unknown_versions(&db, &[SANDBOXES])
        .await
        .is_err());
    let future = doc! {"_id":"sbx_future","document_schema_version":99_i64};
    rows.insert_one(future.clone()).await.unwrap();
    assert_eq!(
        sandbox_quarantine::retained(&rows, future.clone())
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        rows.find_one(doc! {"_id":"sbx_future"}).await.unwrap(),
        Some(future)
    );
    assert!(
        schema::refuse_unknown_versions_with_quarantine(&db, &[SANDBOXES], true)
            .await
            .is_err()
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_holds_corrupt_reservations_and_leaves_absence_visible() {
    use crate::store::sandbox_mongo::WARM_SANDBOXES;
    use layer2_core::sandbox::store::{ReconciliationHomeReservation, SandboxReconciliationStore};
    use layer2_core::SandboxId;

    let (client, name) = database().await;
    let db = client.database(&name);
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for (collection, id, kind) in [
        (
            WARM_SANDBOXES,
            SandboxId("sbx_corrupt_warm".into()),
            "unused",
        ),
        (
            "native_prepared_sandboxes",
            SandboxId("sbx_corrupt_prepared".into()),
            "reservation",
        ),
    ] {
        let rows = db.collection::<Document>(collection);
        let raw = doc! {"_id":id.as_str(),"kind":kind,"document_schema_version":1_i64,"record":"malformed"};
        rows.insert_one(raw.clone()).await.unwrap();
        store.startup_document_containment = false;
        assert!(store
            .unowned_runtime_authority(&id, 1, "fixture")
            .await
            .is_err());
        store.startup_document_containment = true;
        assert!(store
            .unowned_runtime_authority(&id, 1, "fixture")
            .await
            .unwrap());
        assert!(matches!(
            store.unowned_home_reservation(&id).await.unwrap(),
            ReconciliationHomeReservation::Held
        ));
        assert_eq!(
            rows.find_one(doc! {"_id":id.as_str()}).await.unwrap(),
            Some(raw)
        );
    }
    let missing = SandboxId("sbx_missing".into());
    assert!(!store
        .unowned_runtime_authority(&missing, 1, "fixture")
        .await
        .unwrap());
    assert!(matches!(
        store.unowned_home_reservation(&missing).await.unwrap(),
        ReconciliationHomeReservation::Missing
    ));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_preserves_future_sandbox_envelopes() {
    use layer2_core::sandbox::store::{ReconciliationSandbox, SandboxReconciliationStore};

    let (client, name) = database().await;
    let db = client.database(&name);
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.startup_document_containment = true;
    let future = sandbox("sbx_a_future");
    let mut row = sandbox_document(&future, 0).unwrap();
    row.insert("document_schema_version", 99_i64);
    let rows = db.collection::<Document>(SANDBOXES);
    rows.insert_one(row.clone()).await.unwrap();
    let mut healthy = sandbox("sbx_b_healthy");
    healthy.name = "healthy neighbor".into();
    store.create_sandbox(healthy.clone()).await.unwrap();

    assert!(matches!(
        store.reconciliation_sandbox(&future.id).await.unwrap(),
        ReconciliationSandbox::Quarantined
    ));
    let page = store
        .sandbox_runtime_authority(&PageRequest::default())
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, healthy.id);
    assert!(page.next.is_none());
    assert!(
        crate::store::schema::refuse_unknown_versions_with_quarantine(&db, &[SANDBOXES], true)
            .await
            .is_err()
    );
    assert_eq!(
        rows.find_one(doc! {"_id": future.id.as_str()})
            .await
            .unwrap(),
        Some(row)
    );
    db.drop().await.unwrap();
}
