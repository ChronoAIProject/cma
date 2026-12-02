//! MongoDB-backed reconciliation sweep fixtures.

use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox_shard_id;
use layer3_adapter::{RuntimeHandle, SandboxSpec};
use mongodb::bson::{doc, Document};
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use mongodb::{Client, Database};

pub(in crate::sandbox::reconciliation::sweep) async fn traced_mongo(
) -> (Database, MongoSandboxStore, Arc<Mutex<Vec<Document>>>) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI must point at a disposable replica set");
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let queries = Arc::new(Mutex::new(Vec::new()));
    let trace = queries.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_str("find").ok() == Some("sandboxes") {
                trace.lock().unwrap().push(event.command);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let name = format!("cma_b6_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    (client.database(&name), store, queries)
}

pub(in crate::sandbox::reconciliation::sweep) async fn insert(
    db: &Database,
    store: &MongoSandboxStore,
    index: usize,
) -> SandboxId {
    let row = sandbox(index);
    let id = row.id.clone();
    store.create_sandbox(row).await.unwrap();
    let shard = i32::from(sandbox_shard_id(id.as_str()));
    let result = db
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"shard_id": shard}},
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
    id
}

pub(in crate::sandbox::reconciliation::sweep) async fn reconciler(
    store: Arc<MongoSandboxStore>,
    routing: DispatchRouting,
    registered: bool,
) -> (SandboxReconciler, RuntimeHandle) {
    let (_, fixture) = setup(0, Duration::ZERO).await;
    let orphan = fixture
        .adapter
        .provision(&SandboxSpec {
            sandbox_id: "sbx_orphan".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let reconciler = SandboxReconciler::new(
        store.clone(),
        fixture.adapter,
        fixture.policy,
        "test".into(),
    )
    .with_dispatch_routing(routing, store, registered);
    (reconciler, orphan)
}

pub(in crate::sandbox::reconciliation::sweep) async fn contains_runtime(
    reconciler: &SandboxReconciler,
    handle: &RuntimeHandle,
) -> bool {
    reconciler
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .iter()
        .any(|row| &row.handle == handle)
}

pub(in crate::sandbox::reconciliation::sweep) async fn finish(reconciler: &SandboxReconciler) {
    for _ in 0..8 {
        if reconciler.run_due(SystemTime::now()).await.unwrap() {
            return;
        }
    }
    panic!("healthy reconciliation failed to finish");
}
