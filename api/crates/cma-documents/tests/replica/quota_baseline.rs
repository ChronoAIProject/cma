use super::fixtures::{database, Blobs};
use super::test_hooks::TestHooks;
use cma_documents::{
    document_artifacts::{
        digest, CreateDocument, DocumentError, DocumentQuotaStore, DocumentService,
        DocumentSourceReservation,
    },
    mongo_store::{
        Inventory, MongoDocumentQuotaStore, MongoDocumentStore, COLLECTION, QUOTA_COLLECTION,
    },
};
use cma_types::{Authorization, Caller, Capability, SubjectId};
use mongodb::{
    bson::{doc, Document},
    options::{CollectionOptions, ReadConcern, WriteConcern},
    Client, Collection, Database,
};
use std::sync::Arc;

pub(super) fn quota_rows(database: &Database) -> Collection<Document> {
    database.collection_with_options(
        QUOTA_COLLECTION,
        CollectionOptions::builder()
            .read_concern(ReadConcern::majority())
            .write_concern(WriteConcern::majority())
            .build(),
    )
}

fn source(owner: &str, id: u32, body: &[u8]) -> DocumentSourceReservation {
    DocumentSourceReservation {
        owner_hash: digest(owner.as_bytes()),
        document_id: format!("doc_{id:032x}"),
        sha256: digest(body),
        bytes: body.len() as u64,
    }
}

pub(super) fn object_row_id(source: &DocumentSourceReservation) -> String {
    format!(
        "object:{}:{}:{}",
        source.owner_hash, source.document_id, source.sha256
    )
}

fn inventory(id: &str, sources: &[DocumentSourceReservation]) -> Inventory {
    Inventory::parse(
        &serde_json::to_vec(
            &serde_json::json!({"schema_version": 1, "activation_id": id,
            "complete_storage_inventory": true, "writers_drained": true, "objects": sources}),
        )
        .unwrap(),
    )
    .unwrap()
}

pub(super) async fn activate(store: &MongoDocumentQuotaStore, database: &Database) -> Inventory {
    let id = uuid::Uuid::new_v4().to_string();
    store.prepare(&id).await.unwrap();
    let baseline = inventory(&id, &[]);
    store.install(database, &baseline, true).await.unwrap();
    baseline
}

pub(super) async fn usage(rows: &Collection<Document>, owner: &str) -> [i64; 3] {
    let hash = digest(owner.as_bytes());
    let row = rows
        .find_one(doc! {"_id": format!("owner:{hash}")})
        .await
        .unwrap()
        .unwrap();
    [
        row.get_i64("documents").unwrap(),
        row.get_i64("bytes").unwrap(),
        row.get_i64("objects").unwrap(),
    ]
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_baseline_checks_retained_references_before_any_install_and_rejects_wrong_bytes(
) {
    let database = database().await;
    let rows = quota_rows(&database);
    let metadata = Arc::new(MongoDocumentStore::new(
        database.clone(),
        Arc::new(TestHooks),
    ));
    metadata.ensure_indexes().await.unwrap();
    let service = DocumentService::new(metadata.clone(), Arc::new(Blobs::default()));
    let caller = Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let created = service
        .create(
            &caller,
            "legacy",
            CreateDocument {
                title: "Legacy".into(),
                markdown: "retained".into(),
                origin_agent_id: None,
            },
        )
        .await
        .unwrap();
    let quota = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    let id = uuid::Uuid::new_v4().to_string();
    quota.prepare(&id).await.unwrap();
    assert_eq!(
        quota.install(&database, &inventory(&id, &[]), true).await,
        Err(DocumentError::Corrupt)
    );
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1);
    let source = DocumentSourceReservation {
        owner_hash: digest(b"owner"),
        document_id: created.id,
        sha256: created.sha256,
        bytes: created.size_bytes,
    };
    let wrong = DocumentSourceReservation {
        bytes: source.bytes + 1,
        ..source.clone()
    };
    assert_eq!(
        quota
            .install(&database, &inventory(&id, &[wrong]), true)
            .await,
        Err(DocumentError::Corrupt)
    );
    let inventory = inventory(&id, std::slice::from_ref(&source));
    quota.install(&database, &inventory, false).await.unwrap();
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1); // dry-run does not bind or install
    assert_eq!(
        quota.reserve(&source).await,
        Err(DocumentError::Unavailable)
    );
    quota.install(&database, &inventory, true).await.unwrap();
    assert_eq!(usage(&rows, "owner").await, [1, 8, 1]);
    assert!(service
        .source(&caller, &source.document_id, None, None)
        .await
        .is_ok());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_partial_install_resumes_exact_manifest_and_never_overwrites_a_corrupt_row()
{
    let database = database().await;
    let rows = quota_rows(&database);
    let quota = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    let id = uuid::Uuid::new_v4().to_string();
    quota.prepare(&id).await.unwrap();
    let source = source("owner", 1, b"body");
    let inventory = inventory(&id, std::slice::from_ref(&source));
    database.run_command(doc! {"collMod": QUOTA_COLLECTION, "validator": {"kind": {"$ne": "object"}}, "validationLevel": "strict"}).await.unwrap();
    assert_eq!(
        quota.install(&database, &inventory, true).await,
        Err(DocumentError::Unavailable)
    );
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 3); // state, owner, document
    assert_eq!(
        quota.reserve(&source).await,
        Err(DocumentError::Unavailable)
    );
    let changed = self::inventory(&id, &[]);
    assert_eq!(
        quota.install(&database, &changed, true).await,
        Err(DocumentError::Conflict)
    );
    database
        .run_command(doc! {"collMod": QUOTA_COLLECTION, "validator": {}})
        .await
        .unwrap();
    quota.install(&database, &inventory, true).await.unwrap();
    quota.reserve(&source).await.unwrap();
    assert_eq!(usage(&rows, "owner").await, [1, 4, 1]);
    let object_id = object_row_id(&source);
    rows.update_one(doc! {"_id": object_id}, doc! {"$set": {"bytes": 99_i64}})
        .await
        .unwrap();
    assert_eq!(quota.reserve(&source).await, Err(DocumentError::Corrupt));
    assert_eq!(usage(&rows, "owner").await, [1, 4, 1]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_baseline_checks_references_on_both_sides_of_ordered_install() {
    use mongodb::{
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
    };
    use std::sync::Mutex;

    #[derive(Debug, PartialEq, Eq)]
    enum Step {
        References,
        Owner,
        Document,
        Object,
        Checkpoint,
        Promote,
    }

    let original = database().await;
    let steps = Arc::new(Mutex::new(Vec::new()));
    let recorded = steps.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        let step = if event.command.get_str("find").ok() == Some(COLLECTION) {
            Step::References
        } else if event.command.get_str("update").ok() == Some(QUOTA_COLLECTION) {
            let Ok(updates) = event.command.get_array("updates") else {
                return;
            };
            let Some(update) = updates
                .first()
                .and_then(|item| item.as_document())
                .and_then(|item| item.get_document("u").ok())
            else {
                return;
            };
            if let Ok(row) = update.get_document("$setOnInsert") {
                match row.get_str("kind").ok() {
                    Some("owner") => Step::Owner,
                    Some("document") => Step::Document,
                    Some("object") => Step::Object,
                    _ => return,
                }
            } else if update.contains_key("$max") {
                Step::Checkpoint
            } else if update
                .get_document("$set")
                .ok()
                .and_then(|set| set.get_str("phase").ok())
                == Some("ready")
            {
                Step::Promote
            } else {
                return;
            }
        } else {
            return;
        };
        recorded.lock().unwrap().push(step);
    }));
    let database = Client::with_options(options)
        .unwrap()
        .database(original.name());
    let rows = quota_rows(&database);
    let quota = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    let id = uuid::Uuid::new_v4().to_string();
    let inventory = inventory(
        &id,
        &[source("owner", 1, b"first"), source("owner", 1, b"next")],
    );
    quota.prepare(&id).await.unwrap();
    quota.install(&database, &inventory, false).await.unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [Step::References]
    );

    quota.install(&database, &inventory, true).await.unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [
            Step::References,
            Step::Owner,
            Step::Document,
            Step::Object,
            Step::Object,
            Step::Checkpoint,
            Step::References,
            Step::Promote,
        ]
    );
    assert_eq!(usage(&rows, "owner").await, [1, 9, 2]);
    quota.install(&database, &inventory, true).await.unwrap();
    assert!(steps.lock().unwrap().is_empty());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_default_off_unknown_baseline_and_disabled_after_preparation_fail_safely() {
    let database = database().await;
    let rows = quota_rows(&database);
    let off = MongoDocumentQuotaStore::new(&database, false, Arc::new(TestHooks));
    let on = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    let object = source("owner", 1, b"body");
    off.reserve(&object).await.unwrap();
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);
    assert_eq!(on.reserve(&object).await, Err(DocumentError::Unavailable));
    let id = uuid::Uuid::new_v4().to_string();
    on.prepare(&id).await.unwrap();
    for store in [&off, &on] {
        assert_eq!(
            store.reserve(&object).await,
            Err(DocumentError::Unavailable)
        );
    }
    let inventory = inventory(&id, &[]);
    on.install(&database, &inventory, true).await.unwrap();
    on.reserve(&object).await.unwrap();
    assert_eq!(off.reserve(&object).await, Err(DocumentError::Unavailable));
    on.install(&database, &inventory, true).await.unwrap();
    assert_eq!(usage(&rows, "owner").await, [1, 4, 1]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_failed_reservation_transaction_rolls_back_all_counters_and_rows() {
    let database = database().await;
    let rows = quota_rows(&database);
    let store = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    activate(&store, &database).await;
    database.run_command(doc! {"collMod": QUOTA_COLLECTION, "validator": {"kind": {"$ne": "object"}}, "validationLevel": "strict"}).await.unwrap();
    assert_eq!(
        store.reserve(&source("owner", 1, b"body")).await,
        Err(DocumentError::Unavailable)
    );
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1);
    database
        .run_command(doc! {"collMod": QUOTA_COLLECTION, "validator": {}})
        .await
        .unwrap();
    store.reserve(&source("owner", 1, b"body")).await.unwrap();
    assert_eq!(usage(&rows, "owner").await, [1, 4, 1]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_baseline_resumes_after_persisted_progress_without_resetting_usage() {
    let database = database().await;
    let rows = quota_rows(&database);
    let quota = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    let id = uuid::Uuid::new_v4().to_string();
    quota.prepare(&id).await.unwrap();
    let mut sources: Vec<_> = (1..=40)
        .map(|size| source("owner", 1, &vec![b'x'; size]))
        .collect();
    sources.sort_by_key(DocumentSourceReservation::object_key);
    let blocked_id = object_row_id(&sources[35]);
    database.run_command(doc! {"collMod": QUOTA_COLLECTION, "validator": {"_id": {"$ne": blocked_id}}, "validationLevel": "strict"}).await.unwrap();
    let inventory = inventory(&id, &sources);
    assert_eq!(
        quota.install(&database, &inventory, true).await,
        Err(DocumentError::Unavailable)
    );
    let state = rows
        .find_one(doc! {"_id": "activation"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.get_i64("next_row").unwrap(), 32);
    assert!(!cma_documents::rules::checked_activation(
        state.get_i64("document_schema_version").ok(),
        state.get_str("kind").ok(),
        state.get_str("phase").ok(),
        state.get_str("inventory_sha256").ok(),
        state.get_str("activation_id").ok(),
        state.get_i64("baseline_rows").ok(),
        state.get_i64("next_row").ok(),
    ));
    database
        .run_command(doc! {"collMod": QUOTA_COLLECTION, "validator": {}})
        .await
        .unwrap();
    quota.install(&database, &inventory, true).await.unwrap();
    assert_eq!(usage(&rows, "owner").await, [1, 820, 40]);
    quota.reserve(&sources[0]).await.unwrap();
    assert_eq!(usage(&rows, "owner").await, [1, 820, 40]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set with test failpoints"]
async fn document_quota_ambiguous_transaction_commit_reconciles_without_double_charge() {
    let database = database().await;
    let rows = quota_rows(&database);
    let store = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    activate(&store, &database).await;
    let admin = database.client().database("admin");
    admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": {"times": 1}, "data": {
        "failCommands": ["commitTransaction"], "writeConcernError": {"code": 64, "errmsg": "quota fixture uncertain acknowledgement"},
        "errorLabels": ["UnknownTransactionCommitResult"]
    }}).await.unwrap();
    let source = source("owner", 1, b"body");
    let result = store.reserve(&source).await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    result.unwrap();
    store.reserve(&source).await.unwrap();
    assert_eq!(usage(&rows, "owner").await, [1, 4, 1]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_enabled_generations_reject_a_malformed_stored_flag() {
    let database = database().await;
    let rows = quota_rows(&database);
    let namespace = digest(b"quota generation probe");
    let store = MongoDocumentStore::new(database.clone(), Arc::new(TestHooks))
        .with_storage_namespace(Some(namespace.clone()))
        .with_generation_writes(true)
        .quota(true);
    let baseline = activate(&store, &database).await;
    store
        .bind_storage(&baseline.activation, &baseline.digest, &namespace)
        .await
        .unwrap();
    rows.update_one(
        doc! { "_id": "activation" },
        doc! { "$set": { "source_generations": "malformed" } },
    )
    .await
    .unwrap();

    let offered = source("owner", 1, b"body");
    assert_eq!(store.reserve(&offered).await, Err(DocumentError::Corrupt));
    let state = rows
        .find_one(doc! { "_id": "activation" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.get_str("source_generations").unwrap(), "malformed");
    assert!(rows
        .find_one(doc! { "_id": format!("owner:{}", offered.owner_hash) })
        .await
        .unwrap()
        .is_none());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_binding_preserves_exact_namespace_and_generation() {
    let database = database().await;
    let rows = quota_rows(&database);
    let namespace = digest(b"isolated-reclamation-provider");
    let documents = MongoDocumentStore::new(database.clone(), Arc::new(TestHooks))
        .with_source_commits(true)
        .with_storage_namespace(Some(namespace.clone()));
    let quota = documents.quota(true);
    assert_eq!(quota.verify_storage(Some(&namespace), false).await, Ok(()));
    assert_eq!(
        quota.verify_storage(Some(&namespace), true).await,
        Err(DocumentError::Unavailable)
    );

    let baseline = activate(&quota, &database).await;
    let foreign_inventory = digest(b"foreign inventory");
    assert_eq!(
        quota
            .bind_storage(&baseline.activation, &foreign_inventory, &namespace)
            .await,
        Err(DocumentError::Conflict)
    );
    quota
        .bind_storage(&baseline.activation, &baseline.digest, &namespace)
        .await
        .unwrap();
    let stored = rows
        .find_one(doc! {"_id": "activation"})
        .await
        .unwrap()
        .unwrap();
    let bound_at = stored.get_datetime("storage_namespace_bound_at").unwrap();
    assert_eq!(
        stored.get_str("activation_id").unwrap(),
        baseline.activation
    );
    assert_eq!(stored.get_str("inventory_sha256").unwrap(), baseline.digest);
    assert_eq!(
        stored.get_str("storage_namespace_sha256").unwrap(),
        namespace
    );
    assert!(stored.get_bool("source_generations").unwrap());

    let foreign = digest(b"foreign namespace");
    assert_eq!(
        quota
            .bind_storage(&baseline.activation, &baseline.digest, &foreign)
            .await,
        Err(DocumentError::Conflict)
    );
    assert_eq!(
        quota.verify_storage(Some(&foreign), false).await,
        Err(DocumentError::Unavailable)
    );
    quota
        .bind_storage(&baseline.activation, &baseline.digest, &namespace)
        .await
        .unwrap();
    let after = rows
        .find_one(doc! {"_id": "activation"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.get_datetime("storage_namespace_bound_at").unwrap(),
        bound_at
    );
    assert_eq!(
        after.get_str("storage_namespace_sha256").unwrap(),
        namespace
    );
    assert!(after.get_bool("source_generations").unwrap());

    rows.update_one(
        doc! {"_id": "activation"},
        doc! {"$set": {"source_generations": false}},
    )
    .await
    .unwrap();
    assert!(!documents
        .reclamation_prepared(namespace.clone())
        .await
        .unwrap());
    documents
        .prepare_reclamation(namespace.clone())
        .await
        .unwrap();
    assert!(documents.reclamation_prepared(namespace).await.unwrap());
    database.drop().await.unwrap();
}
