use super::fixtures::{create, database, owner, service, Blobs};
use super::test_hooks::TestHooks;
use cma_documents::{document_artifacts::DocumentStore, mongo_store::MongoDocumentStore};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client,
};
use std::sync::{Arc, Mutex};

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_grant_zero_matches_aborts_once_without_committing() {
    let original = database().await;
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = commands.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if matches!(
                event.command_name.as_str(),
                "update" | "abortTransaction" | "commitTransaction"
            ) {
                observed.lock().unwrap().push(event.command_name);
            }
        }
    }));
    let database = Client::with_options(options)
        .unwrap()
        .database(original.name());
    let store = MongoDocumentStore::new(database.clone(), Arc::new(TestHooks));
    store.ensure_indexes().await.unwrap();
    let service = service(&store, Arc::new(Blobs::default()), false);
    let created = service.create(&owner(), "create", create()).await.unwrap();
    let mut offered = store.get(&created.id).await.unwrap().unwrap();
    let unmatched = created.revision + 1;
    offered.metadata.revision = unmatched + 1;
    commands.lock().unwrap().clear();

    assert_eq!(
        store
            .compare_exchange_grant(unmatched, &offered, "guest")
            .await,
        Ok(false)
    );
    assert_eq!(*commands.lock().unwrap(), ["update", "abortTransaction"]);
    assert_eq!(
        store
            .get(&created.id)
            .await
            .unwrap()
            .unwrap()
            .metadata
            .revision,
        created.revision
    );
    database.drop().await.unwrap();
}
