#[path = "deletion_mongo_tests.rs"]
mod deletion_tests;
use super::*;
use crate::mongo_store::{
    source_commit::reconcile_after_majority_read,
    test_hooks::settle_injected_commit,
    MongoDocumentStore,
};
use cma_types::{Authorization, Caller, Capability, SubjectId};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::Mutex;

fn owner() -> Caller {
    Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

fn create() -> CreateDocument {
    CreateDocument {
        title: "Original".into(),
        markdown: "original".into(),
        origin_agent_id: None,
    }
}

fn edit(expected_revision: u64, title: &str, source: Option<&str>) -> UpdateDocument {
    UpdateDocument {
        expected_revision,
        title: Some(title.into()),
        markdown: source.map(str::to_owned),
    }
}

fn service(
    store: &MongoDocumentStore,
    blobs: Arc<memory::MemoryDocumentBlobs>,
    quotas: bool,
) -> Arc<DocumentService> {
    DocumentService::with_storage_quota(
        Arc::new(store.clone()),
        blobs,
        false,
        Some(Arc::new(store.quota(quotas))),
    )
}

fn reservation(id: &str, body: &str) -> DocumentSourceReservation {
    DocumentSourceReservation {
        document_id: id.into(),
        sha256: digest(body.as_bytes()),
        bytes: body.len() as u64,
        owner_hash: digest(b"owner"),
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_source_commits_recover_the_winning_attempt_timestamps() {
    let database = database().await;
    let starts = Arc::new(Mutex::new(Vec::new()));
    let observed = starts.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_bool("startTransaction").ok() == Some(true) {
                observed.lock().unwrap().push(event.command_name);
            }
        }
    }));
    let database = Client::with_options(options)
        .unwrap()
        .database(database.name());
    let store =
        MongoDocumentStore::new(database.clone(), Arc::new(TestHooks)).with_source_commits(true);
    store.ensure_indexes().await.unwrap();
    let quota = store.quota(true);
    activate(&quota, &database, &[]).await;
    let service = service(&store, Arc::new(memory::MemoryDocumentBlobs::default()), true);
    let owner = owner();
    starts.lock().unwrap().clear();
    let created = service.create(&owner, "create", create()).await.unwrap();
    // Reservation reads the durable generation gate before publication opens
    // its own read-first transaction.
    assert_eq!(*starts.lock().unwrap(), ["find", "find"]);
    let mut alternate = store.get(&created.id).await.unwrap().unwrap();
    let timestamp = "2026-01-01T00:00:00Z";
    alternate.metadata.created_at = timestamp.into();
    alternate.metadata.updated_at = timestamp.into();
    alternate.revisions[0].metadata.created_at = timestamp.into();
    assert_ne!(created, alternate.metadata);
    assert!(!reconcile_after_majority_read(
        &store,
        &alternate,
        &reservation(&created.id, "original"),
        None,
    )
    .await
    .unwrap());
    assert_eq!(
        service.create(&owner, "create", create()).await.unwrap(),
        created
    );

    let body = edit(1, "Edited", Some("replacement"));
    starts.lock().unwrap().clear();
    let updated = service
        .update(&owner, &created.id, "edit", body.clone())
        .await
        .unwrap();
    assert_eq!(*starts.lock().unwrap(), ["find", "find"]);
    let mut alternate = store.get(&created.id).await.unwrap().unwrap();
    alternate.metadata.updated_at = timestamp.into();
    alternate.revisions.last_mut().unwrap().metadata.created_at = timestamp.into();
    let key = alternate.receipts.keys().next().unwrap().clone();
    alternate.receipts.get_mut(&key).unwrap().outcome.document = alternate.metadata.clone();
    assert_ne!(updated, alternate.metadata);
    assert!(!reconcile_after_majority_read(
        &store,
        &alternate,
        &reservation(&created.id, "replacement"),
        Some((1, &key)),
    )
    .await
    .unwrap());
    assert_eq!(
        service
            .update(&owner, &created.id, "edit", body)
            .await
            .unwrap(),
        updated
    );
    assert_eq!(usage(&quota, "owner").await, [1, 19, 2]);
    assert_eq!(
        quota
            .rows
            .count_documents(doc! { "kind": "source_commit" })
            .await
            .unwrap(),
        2
    );
    database.drop().await.unwrap();
}
