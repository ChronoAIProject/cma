use crate::sandbox::worker::fenced_timeout::{constructed, OperationContext};
use crate::store::MongoSandboxStore;
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use futures_util::TryStreamExt;
use layer2_core::sandbox::agent_io::{
    AdmissionReceipt, AdmittedAgentCommand, AgentCommandStore, AgentResponseStatus,
};
use layer2_core::sandbox::store::SandboxEventStore;
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind, SandboxStatus};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::{ClientOptions, ReadConcern};
use mongodb::{Client, Database};
use std::sync::{Arc, Mutex};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn prepared_create_terminal_reconciles_committed_reply_loss() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let prefix = format!("cma_prepared_terminal_{}", uuid::Uuid::new_v4().simple());
    let commits = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&commits);
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(prefix.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "commitTransaction" {
                recorded.lock().unwrap().push((
                    event.command.get_document("lsid").unwrap().clone(),
                    event.command.get("txnNumber").unwrap().clone(),
                ));
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let loss = CommitReplyLoss {
        admin: client.database("admin"),
        app_name: prefix.clone(),
        commits,
    };
    constructed(|| super::prepared_terminal_transactions(&client, &prefix, Some(&loss))).await;
}

pub(super) struct CommitReplyLoss {
    admin: Database,
    app_name: String,
    commits: Arc<Mutex<Vec<(Document, Bson)>>>,
}

impl CommitReplyLoss {
    pub(super) fn clear_commits(&self) {
        self.commits.lock().unwrap().clear();
    }

    pub(super) fn assert_no_commit(&self) {
        assert!(self.commits.lock().unwrap().is_empty());
    }

    pub(super) async fn arm(&self) -> i64 {
        self.clear_commits();
        let response = self
            .admin
            .run_command(doc! {
                "configureFailPoint": "failCommand",
                "mode": "alwaysOn",
                "data": {
                    "appName": &self.app_name,
                    "failCommands": ["commitTransaction"],
                    "errorLabels": [mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT],
                    // MongoDB error_codes.yml assigns 50 to MaxTimeMSExpired.
                    // The write concern error follows execution of the commit.
                    "writeConcernError": {
                        "code": 50_i32,
                        "codeName": "MaxTimeMSExpired",
                        "errmsg": "injected Prepared Sandbox commit acknowledgement loss",
                    },
                },
            })
            .await
            .unwrap();
        entries(&response)
    }

    pub(super) async fn finish(&self, before: i64) {
        let response = self
            .admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .expect("disable commit fault before assertions");
        let commits = self.commits.lock().unwrap();
        assert!(commits.len() >= 5, "commit must exhaust its retry budget");
        assert_eq!(
            entries(&response) - before,
            i64::try_from(commits.len()).unwrap()
        );
        assert!(
            commits.iter().all(|commit| commit == &commits[0]),
            "all ambiguous replies must belong to one transaction"
        );
    }
}

fn entries(response: &Document) -> i64 {
    response
        .get_i64("count")
        .or_else(|_| response.get_i32("count").map(i64::from))
        .expect("failCommand must report its invocation count")
}

pub(super) async fn first_command(
    database: &Database,
    store: &MongoSandboxStore,
    receipt: &AdmissionReceipt,
) -> AdmittedAgentCommand {
    let command = store
        .get_command(&receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&command.receipt, receipt);
    assert_eq!(command.status, AgentResponseStatus::Queued);
    assert!(command.work.lease.is_none());
    let row = command_row(database, receipt).await;
    assert_eq!(row.get_str("status").unwrap(), "pending_startup");
    command
}

pub(super) async fn assert_settled_first_command(
    database: &Database,
    store: &MongoSandboxStore,
    original: &AdmittedAgentCommand,
    startup_fence: u64,
    rollback: bool,
) {
    let command_id = &original.receipt.envelope.command_id;
    let settled = store.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(settled.receipt, original.receipt);
    assert_eq!(settled.revision, original.revision + 1);
    assert!(settled.work.lease.is_none());
    let row = command_row(database, &original.receipt).await;
    let expected_fence = i64::try_from(startup_fence).unwrap();
    if rollback {
        assert_eq!(settled.status, AgentResponseStatus::Failed);
        assert_eq!(row.get_str("status").unwrap(), "failed");
        assert_eq!(
            row.get_i64("startup_failure_fence").unwrap(),
            expected_fence
        );
        assert!(!row.contains_key("startup_release_fence"));
    } else {
        assert_eq!(settled.status, AgentResponseStatus::Queued);
        assert_eq!(row.get_str("status").unwrap(), "queued");
        assert_eq!(
            row.get_i64("startup_release_fence").unwrap(),
            expected_fence
        );
        assert!(!row.contains_key("startup_failure_fence"));
    }
}

async fn command_row(database: &Database, receipt: &AdmissionReceipt) -> Document {
    let commands = read_rows(
        database,
        "agent_commands",
        doc! {"agent_id": receipt.envelope.agent_id.as_str()},
    )
    .await;
    let [command]: [Document; 1] = commands
        .try_into()
        .expect("exactly one command must belong to the prepared Agent");
    assert_eq!(
        command.get_str("_id").unwrap(),
        receipt.envelope.command_id.as_str()
    );
    command
}

#[derive(Debug, PartialEq)]
pub(super) struct TerminalSnapshot {
    parent: Document,
    rows: Vec<(&'static str, Vec<Document>)>,
    debts: Vec<Document>,
    events: Vec<SandboxEvent>,
}

impl TerminalSnapshot {
    pub(super) async fn read(
        database: &Database,
        store: &MongoSandboxStore,
        sandbox_id: &SandboxId,
    ) -> Self {
        let parent = database
            .collection::<Document>("sandboxes")
            .find_one(doc! {"_id": sandbox_id.as_str()})
            .read_concern(ReadConcern::majority())
            .await
            .unwrap()
            .unwrap();
        let mut rows = Vec::new();
        for collection in [
            "workspaces",
            "worktrees",
            "agents",
            "native_prepared_sandboxes",
            "agent_commands",
            "agent_command_orders",
        ] {
            rows.push((collection, read_rows(database, collection, doc! {}).await));
        }
        let debts = read_rows(
            database,
            OUTBOX_DEBTS,
            doc! {"sandbox_id": sandbox_id.as_str()},
        )
        .await;
        let events = store.sandbox_events(sandbox_id, 0, 100).await.unwrap();
        Self {
            parent,
            rows,
            debts,
            events,
        }
    }

    pub(super) fn assert_outcome(
        &self,
        previous_events: &[SandboxEvent],
        ctx: &OperationContext,
        rollback: bool,
    ) {
        let status = if rollback { "failed" } else { "active" };
        assert_eq!(self.parent.get_str("status").unwrap(), status);
        let lease = self.parent.get_document("op_lease").unwrap();
        assert_eq!(lease.get_str("op_id").unwrap(), ctx.lease.op_id);
        let terminal = self.parent.get_document("op_terminal_result").unwrap();
        assert_eq!(
            terminal.get_i64("op_fence").unwrap(),
            i64::try_from(ctx.lease.op_fence).unwrap()
        );
        let events = self.events.strip_prefix(previous_events).unwrap();
        let home_releases: Vec<_> = self
            .debts
            .iter()
            .filter(|debt| debt.get_str("kind").ok() == Some("home_storage_release"))
            .collect();
        if rollback {
            let [event] = events else {
                panic!("expected one failed Sandbox event after rollback: {events:?}");
            };
            assert!(matches!(&event.kind, SandboxEventKind::Failed { .. }));
            let [release] = home_releases.as_slice() else {
                panic!("expected one Home release for the retained operation");
            };
            assert_eq!(release.get_str("op_id").unwrap(), ctx.lease.op_id);
            assert_eq!(
                release.get_i64("op_fence").unwrap(),
                i64::try_from(ctx.lease.originating_fence()).unwrap()
            );
        } else {
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(
                        &event.kind,
                        SandboxEventKind::StatusChanged {
                            from: SandboxStatus::Provisioning,
                            to: SandboxStatus::Active,
                        }
                    ))
                    .count(),
                1
            );
            assert!(home_releases.is_empty());
        }
    }
}

async fn read_rows(database: &Database, collection: &str, filter: Document) -> Vec<Document> {
    database
        .collection::<Document>(collection)
        .find(filter)
        .read_concern(ReadConcern::majority())
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}
