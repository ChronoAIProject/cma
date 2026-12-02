use super::*;
use mongodb::{
    bson::{doc, Document},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client, Database,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    OnceLock,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn numbered_stop_refuses_workspace_changed_before_the_execution_read() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let writer = Client::with_uri_str(&uri).await.unwrap();
    let target = Arc::new(OnceLock::<(Database, WorkspaceId)>::new());
    let dispatch_reads = Arc::new(AtomicUsize::new(0));
    options.command_event_handler = Some(EventHandler::callback({
        let target = target.clone();
        let dispatch_reads = dispatch_reads.clone();
        let runtime = tokio::runtime::Handle::current();
        move |event| {
            let (Some((database, id)), CommandEvent::Started(event)) = (target.get(), event) else {
                return;
            };
            let filter_id = event
                .command
                .get_document("filter")
                .ok()
                .and_then(|filter| filter.get_str("_id").ok());
            if event.db != database.name()
                || event.command.get_str("find").ok() != Some("workspaces")
                || event.command.contains_key("autocommit")
                || filter_id != Some(id.as_str())
            {
                return;
            }
            // Allow the first post-claim guard to read Ready. Change the
            // second read's result immediately before it reaches Mongo.
            if dispatch_reads.fetch_add(1, Ordering::SeqCst) == 1 {
                tokio::task::block_in_place(|| {
                    runtime.block_on(change_workspace_before_read(database, id));
                });
            }
        }
    }));
    let fixture = SettlementFixture::with_client(Client::with_options(options).unwrap()).await;
    let agent = &fixture.agent;
    let admitted = fixture.admit_owner_stop(layer2_core::now_rfc3339()).await;
    let candidate = fixture.scoped.candidate(&agent.id).await;
    let database = writer.database(fixture.scoped.database.name());
    target
        .set((database.clone(), agent.workspace_id.clone()))
        .unwrap();
    fixture
        .faults
        .lock()
        .unwrap()
        .push_back(StopFault::ProviderUnavailable);

    let outcome = fixture.scoped.run(&candidate).await;
    assert_eq!(dispatch_reads.load(Ordering::SeqCst), 2);
    assert_eq!(
        fixture.faults.lock().unwrap().len(),
        1,
        "Stop reached the runtime after the Workspace changed"
    );
    assert_eq!(outcome, ScheduleOutcome::Completed);
    fixture.assert_pending(&admitted).await;
    let workspace = database
        .collection::<Document>("workspaces")
        .find_one(doc! {"_id": agent.workspace_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.get_str("status").unwrap(), "failed");
    database.drop().await.unwrap();
}

async fn change_workspace_before_read(database: &Database, id: &WorkspaceId) {
    let workspaces = database.collection::<Document>("workspaces");
    let update = workspaces.update_one(
        doc! {"_id": id.as_str(), "status": "ready"},
        doc! {"$set": {"status": "failed", "record.status": "failed"}},
    );
    let result = tokio::time::timeout(Duration::from_secs(10), async { update.await })
        .await
        .expect("independent Workspace write timed out")
        .unwrap();
    assert_eq!(result.matched_count, 1);
}
