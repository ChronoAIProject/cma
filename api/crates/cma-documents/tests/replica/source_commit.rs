use super::fixtures::{create, database, owner, service, Blobs};
use super::quota_baseline::{activate, object_row_id, quota_rows, usage};
use super::test_hooks::{settle_injected_commit, TestHooks};
use cma_documents::{
    document_artifacts::{
        digest, DocumentBlobStore, DocumentError, DocumentQuotaStore, DocumentSourceReservation,
        UpdateDocument,
    },
    mongo_store::{MongoDocumentStore, COLLECTION},
};
use mongodb::{
    bson::{doc, Document},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client, Collection, Database,
};
use std::sync::{Arc, Mutex};
use tokio::sync::Barrier;

#[derive(Default)]
struct ControlledBlobs {
    store: Blobs,
    pause: tokio::sync::Mutex<Option<Arc<Barrier>>>,
    pending_failpoint: tokio::sync::Mutex<Option<(Database, CommitFault)>>,
}

enum CommitFault {
    LostAcknowledgement,
    Unresolved,
    UncertainDuplicateInsert,
}

#[async_trait::async_trait]
impl DocumentBlobStore for ControlledBlobs {
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), DocumentError> {
        self.store.put(key, bytes).await?;
        let barrier = self.pause.lock().await.clone();
        if let Some(barrier) = barrier {
            barrier.wait().await;
        }
        if let Some((admin, fault)) = self.pending_failpoint.lock().await.take() {
            // The reservation has committed by the time object storage is called.
            let (command, mut data) = match fault {
                CommitFault::LostAcknowledgement => (
                    "commitTransaction",
                    doc! {
                        "writeConcernError": { "code": 64, "errmsg": "fixture lost acknowledgement" },
                    },
                ),
                CommitFault::Unresolved => (
                    "commitTransaction",
                    doc! {
                        "errorCode": 1,
                        "errorLabels": ["UnknownTransactionCommitResult"],
                    },
                ),
                CommitFault::UncertainDuplicateInsert => (
                    "insert",
                    doc! {
                        "errorCode": 11_000,
                        "errorLabels": ["UnknownTransactionCommitResult"],
                    },
                ),
            };
            data.insert("failCommands", vec![command]);
            admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand",
                    "mode": "alwaysOn",
                    "data": data,
                })
                .await
                .unwrap();
        }
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>, DocumentError> {
        self.store.get(key).await
    }
}

fn edit(expected_revision: u64, title: &str, source: Option<&str>) -> UpdateDocument {
    UpdateDocument {
        expected_revision,
        title: Some(title.into()),
        markdown: source.map(str::to_owned),
    }
}

pub(super) fn reservation(id: &str, body: &str) -> DocumentSourceReservation {
    DocumentSourceReservation {
        document_id: id.into(),
        sha256: digest(body.as_bytes()),
        bytes: body.len() as u64,
        owner_hash: digest(b"owner"),
    }
}

fn charged_row(source: &DocumentSourceReservation) -> Document {
    doc! {
        "_id": object_row_id(source),
        "document_schema_version": 1_i64,
        "kind": "object",
        "bytes": source.bytes as i64,
    }
}

fn source_commit_row(source: &DocumentSourceReservation) -> Document {
    doc! {
        "_id": format!("source_commit:{}:{}:{}", source.owner_hash, source.document_id, source.sha256),
        "document_schema_version": 1_i64,
        "kind": "source_commit",
        "owner_hash": &source.owner_hash,
        "document_id": &source.document_id,
        "sha256": &source.sha256,
        "bytes": source.bytes as i64,
    }
}

async fn marker(rows: &Collection<Document>, id: &str, body: &str) -> Option<Document> {
    let source = reservation(id, body);
    let expected = source_commit_row(&source);
    rows.find_one(doc! { "_id": &expected["_id"] })
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_source_commits_preserve_predecessor_rows_and_title_only_edits() {
    let database = database().await;
    let rows = quota_rows(&database);
    let predecessor = MongoDocumentStore::new(database.clone(), Arc::new(TestHooks));
    predecessor.ensure_indexes().await.unwrap();
    let enabled = predecessor.with_source_commits(true);
    let quota = enabled.quota(true);
    activate(&quota, &database).await;
    let blobs = Arc::new(ControlledBlobs::default());
    let owner = owner();
    let legacy = service(&predecessor, blobs.clone(), true);
    let current = service(&enabled, blobs.clone(), true);
    let historical = legacy.create(&owner, "legacy", create()).await.unwrap();
    current
        .update(&owner, &historical.id, "title", edit(1, "Rename", None))
        .await
        .unwrap();
    assert_eq!(marker(&rows, &historical.id, "original").await, None);

    let created = current.create(&owner, "current", create()).await.unwrap();
    let source = reservation(&created.id, "original");
    let charged = charged_row(&source);
    assert_eq!(
        rows.find_one(doc! { "_id": &charged["_id"] })
            .await
            .unwrap(),
        Some(charged)
    );
    assert_eq!(
        marker(&rows, &created.id, "original").await,
        Some(source_commit_row(&source))
    );
    predecessor.quota(true).reserve(&source).await.unwrap();
    assert_eq!(
        legacy.read(&owner, &created.id, None).await.unwrap(),
        created
    );
    assert_eq!(usage(&rows, "owner").await, [2, 16, 2]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_source_commits_distinguish_losing_and_identical_uploads() {
    let database = database().await;
    let rows = quota_rows(&database);
    let store =
        MongoDocumentStore::new(database.clone(), Arc::new(TestHooks)).with_source_commits(true);
    store.ensure_indexes().await.unwrap();
    let quota = store.quota(true);
    activate(&quota, &database).await;
    let blobs = Arc::new(ControlledBlobs::default());
    let service = service(&store, blobs.clone(), true);
    let owner = owner();
    let created = service.create(&owner, "create", create()).await.unwrap();

    for (revision, sources) in [(1, ["different-a", "different-b"]), (3, ["same", "same"])] {
        *blobs.pause.lock().await = Some(Arc::new(Barrier::new(2)));
        let keys = [format!("edit-{revision}-a"), format!("edit-{revision}-b")];
        let edits = [
            edit(revision, "First", Some(sources[0])),
            edit(revision, "Second", Some(sources[1])),
        ];
        let (first, second) = tokio::join!(
            service.update(&owner, &created.id, &keys[0], edits[0].clone()),
            service.update(&owner, &created.id, &keys[1], edits[1].clone()),
        );
        *blobs.pause.lock().await = None;
        let (winner, loser, outcome) = match (first, second) {
            (Ok(result), Err(DocumentError::Conflict)) => (0, 1, result),
            (Err(DocumentError::Conflict), Ok(result)) => (1, 0, result),
            other => panic!("expected one winning edit: {other:?}"),
        };
        for (i, body) in sources.into_iter().enumerate() {
            let source = reservation(&created.id, body);
            let charged = charged_row(&source);
            assert_eq!(
                rows.find_one(doc! { "_id": &charged["_id"] })
                    .await
                    .unwrap(),
                Some(charged)
            );
            assert_eq!(
                marker(&rows, &created.id, body).await,
                (i == winner || sources[0] == sources[1]).then(|| source_commit_row(&source))
            );
        }
        service
            .update(
                &owner,
                &created.id,
                &format!("advance-{revision}"),
                edit(revision + 1, "Advance", None),
            )
            .await
            .unwrap();
        assert_eq!(
            service
                .update(&owner, &created.id, &keys[winner], edits[winner].clone())
                .await
                .unwrap(),
            outcome
        );
        assert_eq!(
            service
                .update(&owner, &created.id, &keys[loser], edits[loser].clone())
                .await,
            Err(DocumentError::Conflict)
        );
    }
    assert_eq!(usage(&rows, "owner").await, [1, 34, 4]);
    let reused = service
        .update(
            &owner,
            &created.id,
            "repeat-source",
            edit(5, "Reuse", Some("same")),
        )
        .await
        .unwrap();
    assert_eq!(reused.revision, 6);
    assert_eq!(usage(&rows, "owner").await, [1, 34, 4]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set with test failpoints"]
async fn document_quota_source_commits_reconcile_uncertain_creation_and_edit() {
    let database = database().await;
    let rows = quota_rows(&database);
    let admin = database.client().database("admin");
    let store =
        MongoDocumentStore::new(database.clone(), Arc::new(TestHooks)).with_source_commits(true);
    store.ensure_indexes().await.unwrap();
    let quota = store.quota(true);
    activate(&quota, &database).await;
    let blobs = Arc::new(ControlledBlobs::default());
    let service = service(&store, blobs.clone(), true);
    let owner = owner();
    *blobs.pending_failpoint.lock().await = Some((admin.clone(), CommitFault::LostAcknowledgement));
    let first = service.create(&owner, "create", create()).await;
    settle_injected_commit(&admin, &database).await;
    assert_eq!(
        rows.count_documents(doc! { "kind": "source_commit" })
            .await
            .unwrap(),
        1
    );
    let created = service.create(&owner, "create", create()).await.unwrap();
    match first {
        Ok(response) => assert_eq!(response, created),
        Err(error) => assert_eq!(error, DocumentError::Unavailable),
    }
    assert!(marker(&rows, &created.id, "original").await.is_some());

    let body = edit(1, "Edited", Some("uncertain"));
    *blobs.pending_failpoint.lock().await = Some((admin.clone(), CommitFault::Unresolved));
    let unresolved = service
        .update(&owner, &created.id, "edit", body.clone())
        .await;
    settle_injected_commit(&admin, &database).await;
    assert_eq!(unresolved, Err(DocumentError::Unavailable));
    assert_eq!(
        service.read(&owner, &created.id, None).await.unwrap(),
        created
    );
    assert!(marker(&rows, &created.id, "uncertain").await.is_none());
    assert_eq!(usage(&rows, "owner").await, [1, 17, 2]);
    let updated = service
        .update(&owner, &created.id, "edit", body.clone())
        .await
        .unwrap();
    assert_eq!(updated.revision, 2);
    assert_eq!(
        service
            .update(&owner, &created.id, "edit", body)
            .await
            .unwrap(),
        updated
    );
    assert!(marker(&rows, &created.id, "uncertain").await.is_some());
    assert_eq!(usage(&rows, "owner").await, [1, 17, 2]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_uncertain_duplicate_does_not_read_a_creation_winner() {
    let original = database().await;
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = commands.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_str(&event.command_name).ok() == Some(COLLECTION) {
                observed.lock().unwrap().push(event.command_name);
            }
        }
    }));
    let database = Client::with_options(options)
        .unwrap()
        .database(original.name());
    let rows = quota_rows(&database);
    let store =
        MongoDocumentStore::new(database.clone(), Arc::new(TestHooks)).with_source_commits(true);
    store.ensure_indexes().await.unwrap();
    let quota = store.quota(true);
    activate(&quota, &database).await;

    let admin = database.client().database("admin");
    let blobs = Arc::new(ControlledBlobs::default());
    let service = service(&store, blobs.clone(), true);
    *blobs.pending_failpoint.lock().await =
        Some((admin.clone(), CommitFault::UncertainDuplicateInsert));
    commands.lock().unwrap().clear();
    let result = service.create(&owner(), "uncertain-insert", create()).await;
    settle_injected_commit(&admin, &database).await;

    assert_eq!(result, Err(DocumentError::Unavailable));
    assert_eq!(*commands.lock().unwrap(), ["find", "find", "insert"]);
    assert_eq!(usage(&rows, "owner").await, [1, 8, 1]);
    let created = service
        .create(&owner(), "uncertain-insert", create())
        .await
        .unwrap();
    assert_eq!(created.revision, 1);
    assert_eq!(usage(&rows, "owner").await, [1, 8, 1]);
    database.drop().await.unwrap();
}
