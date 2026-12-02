use super::*;
use crate::sandbox::worker::native_create::ColdCreateReceipt;
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WriteConflict {
    Once,
    ExhaustBudget,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn cold_phase_c_workspace_write_conflict_retries_at_the_same_fence() {
    for fault in [WriteConflict::Once, WriteConflict::ExhaustBudget] {
        Box::pin(exercise_with_write_conflict(
            Occupancy::SameOrigin,
            Some(fault),
        ))
        .await;
    }
}

impl WriteConflict {
    pub(super) async fn publish(
        self,
        database: &mongodb::Database,
        ctx: &OperationContext,
        receipt: ColdCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("disposable replica set with failpoints enabled");
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        let app = format!("phase-c-conflict-{}", uuid::Uuid::new_v4().simple());
        options.app_name = Some(app.clone());
        let writes = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&writes);
        options.command_event_handler = Some(EventHandler::callback(move |event| match event {
            CommandEvent::Started(event) if is_publication_update(&event.command) => {
                observed.lock().unwrap().push(event.command);
            }
            _ => {}
        }));
        let client = mongodb::Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, database.name())
            .await
            .unwrap();
        let custody = store.create_credential_custody_fixture().await;
        writes.lock().unwrap().clear();
        let admin = client.database("admin");
        let (times, expected_faults, attempts) = match self {
            Self::Once => (1_i32, 1, 2),
            // Leave a fourth fault armed to detect any attempt past the bound.
            Self::ExhaustBudget => (4, 3, 3),
        };
        let armed = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": times},
                "data": {
                    "appName": app,
                    "namespace": format!("{}.workspaces", database.name()),
                    "failCommands": ["update"],
                    "errorCode": 112_i32,
                    "errorLabels": ["TransientTransactionError"],
                },
            })
            .await
            .unwrap();
        let result = Box::pin(store.commit_cold_create(ctx, &custody, receipt, at)).await;
        let disarmed = admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(
            failpoint_count(&disarmed) - failpoint_count(&armed),
            expected_faults
        );
        assert_same_fence_attempts(&writes.lock().unwrap(), ctx, attempts);
        result
    }
}

fn is_publication_update(command: &Document) -> bool {
    match command.get_str("update").ok() {
        Some("sandboxes") => command.get_str("comment").ok() == Some("lifecycle.transition"),
        Some("workspaces") => true,
        _ => false,
    }
}

fn assert_same_fence_attempts(writes: &[Document], ctx: &OperationContext, attempts: usize) {
    assert_eq!(writes.len(), attempts * 2, "{writes:?}");
    let mut transactions = Vec::new();
    let mut first_parent_selector = None;
    let mut first_workspace_selector = None;
    let workspace_id = ctx.keys().bootstrap_workspace_id(0);
    for pair in writes.chunks_exact(2) {
        let parent = &pair[0];
        let workspace = &pair[1];
        assert_eq!(parent.get_str("update").unwrap(), "sandboxes");
        assert_eq!(workspace.get_str("update").unwrap(), "workspaces");
        let transaction = (
            parent.get("lsid").unwrap(),
            parent.get("txnNumber").unwrap(),
        );
        assert_eq!(workspace.get("lsid"), Some(transaction.0));
        assert_eq!(workspace.get("txnNumber"), Some(transaction.1));
        assert!(
            !transactions.contains(&transaction),
            "must open a fresh transaction"
        );
        transactions.push(transaction);

        let selector = update_selector(parent);
        assert_eq!(selector.get_str("_id").unwrap(), ctx.sandbox_id.as_str());
        assert_eq!(
            selector.get_i64("op_lease.op_fence").unwrap(),
            i64::try_from(ctx.lease.op_fence).unwrap(),
        );
        assert_eq!(*first_parent_selector.get_or_insert(selector), selector);
        let selector = update_selector(workspace);
        assert_eq!(selector.get_str("_id").unwrap(), workspace_id.as_str());
        assert_eq!(*first_workspace_selector.get_or_insert(selector), selector);
    }
}

fn update_selector(command: &Document) -> &Document {
    let [write] = command.get_array("updates").unwrap().as_slice() else {
        panic!("expected one write in each Phase C update command");
    };
    write.as_document().unwrap().get_document("q").unwrap()
}

fn failpoint_count(reply: &Document) -> i64 {
    reply
        .get_i64("count")
        .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
}
