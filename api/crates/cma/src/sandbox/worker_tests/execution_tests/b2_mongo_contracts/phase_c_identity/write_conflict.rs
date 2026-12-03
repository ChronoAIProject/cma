use super::*;
use crate::sandbox::worker::native_create::ColdCreateReceipt;
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WriteConflict {
    Once,
    ExhaustBudget,
    /// Phase C entered with an expiry that has since passed, while renewal
    /// keeps the same custody live in the record.
    Renewed,
    /// Phase C entered with live custody that lapses while the conflict is
    /// held.
    Expired,
}

/// Custody the `Expired` control holds at Phase C entry. The held conflict
/// outlasts it.
const EXPIRING_MS: i64 = 3_000;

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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn cold_phase_c_write_conflict_retries_while_renewed_custody_is_live() {
    for fault in [WriteConflict::Renewed, WriteConflict::Expired] {
        Box::pin(exercise_with_write_conflict(
            Occupancy::SameOrigin,
            Some(fault),
        ))
        .await;
    }
}

impl WriteConflict {
    /// The context with which Phase C starts. Renewal then moves only the
    /// stored expiry, with the same single-field write as the renewer.
    pub(super) async fn enter(
        self,
        database: &mongodb::Database,
        ctx: &OperationContext,
    ) -> OperationContext {
        let now = server_time_ms(database).await;
        let (entered, stored) = match self {
            Self::Once | Self::ExhaustBudget => return ctx.clone(),
            Self::Renewed => (now - 1_000, now + 60_000),
            Self::Expired => (now + EXPIRING_MS, now + EXPIRING_MS),
        };
        let renewed = database
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": ctx.sandbox_id.as_str()},
                doc! {"$set": {"op_lease.lease_until_ms": stored}},
            )
            .await
            .unwrap();
        assert_eq!(renewed.matched_count, 1);
        let mut ctx = ctx.clone();
        ctx.lease.lease_until_ms = entered;
        ctx
    }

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
            Self::Once | Self::Renewed | Self::Expired => (1_i32, 1, 2),
            // Leave a fourth fault armed to detect any attempt past the bound.
            Self::ExhaustBudget => (4, 3, 3),
        };
        let mut data = doc! {
            "appName": app,
            "namespace": format!("{}.workspaces", database.name()),
            "failCommands": ["update"],
            "errorCode": 112_i32,
            "errorLabels": ["TransientTransactionError"],
        };
        if self == Self::Expired {
            // Hold the conflict until the stored custody has lapsed.
            data.insert("blockConnection", true);
            data.insert("blockTimeMS", i32::try_from(EXPIRING_MS + 1_000).unwrap());
        }
        let armed = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": times}, "data": data,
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
        let writes = writes.lock().unwrap();
        if self == Self::Expired {
            // The retry's guarded parent write finds no live custody, so no
            // Workspace write follows it.
            let [first @ .., retry] = writes.as_slice() else {
                panic!("expected the first attempt and the refused retry");
            };
            assert_same_fence_attempts(first, ctx, 1);
            assert_eq!(update_selector(retry), update_selector(&first[0]));
        } else {
            assert_same_fence_attempts(&writes, ctx, attempts);
        }
        result
    }
}

async fn server_time_ms(database: &mongodb::Database) -> i64 {
    database
        .client()
        .database("admin")
        .run_command(doc! {"hello": 1})
        .await
        .unwrap()
        .get_datetime("localTime")
        .unwrap()
        .timestamp_millis()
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
