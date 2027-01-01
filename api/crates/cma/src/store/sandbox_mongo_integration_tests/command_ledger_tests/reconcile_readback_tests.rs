use super::*;
use crate::store::agent_commands::{reconcile, reconcile_readback};
use crate::store::sandbox_mongo::TRANSACTION_ATTEMPTS;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use serde_json::Value;
use std::io::{self, Write};
use tokio::sync::{watch, Notify};
use tracing::instrument::WithSubscriber;

const RETRY_MESSAGE: &str = "Dispatched command reconciliation failed; scheduling retry";
const SETTLEMENT_EVENT: &str = "agent_command_reconciliation_settled";

#[derive(Clone, Default)]
struct SettlementLog {
    bytes: Arc<Mutex<Vec<u8>>>,
    written: Arc<Notify>,
}

impl Write for SettlementLog {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes.lock().unwrap().extend_from_slice(bytes);
        self.written.notify_one();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl SettlementLog {
    fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync + 'static {
        let output = self.clone();
        tracing_subscriber::fmt()
            .json()
            .with_writer(move || output.clone())
            .finish()
    }

    fn reconciliation_events(&self) -> Vec<Value> {
        let bytes = self.bytes.lock().unwrap();
        std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["fields"].clone())
            .filter(|fields| {
                fields["event"] == SETTLEMENT_EVENT || fields["message"] == RETRY_MESSAGE
            })
            .collect()
    }

    fn settlements(&self) -> Vec<Value> {
        self.reconciliation_events()
            .into_iter()
            .filter(|fields| fields["event"] == SETTLEMENT_EVENT)
            .collect()
    }

    fn assert_readback(&self, id: &AgentCommandId, attempt: usize) {
        let rows = self.settlements();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["command_id"], id.as_str());
        assert_settlement(&rows[0], attempt, "majority_readback", "commit_unknown");
    }
}

fn assert_settlement(event: &Value, attempt: usize, confirmation: &str, outcome: &str) {
    assert_eq!(event["event"], SETTLEMENT_EVENT);
    assert_eq!(event["transaction_attempt"], attempt);
    assert_eq!(event["status"], "Completed");
    assert_eq!(event["confirmation"], confirmation);
    assert_eq!(event["attempt_outcome"], outcome);
}

async fn run_dispatched_with_fault(times: i32, mut fault: Document) -> Vec<Value> {
    let (client, app, name) = fault_client().await;
    let (store, agent, command, execution) = working(&client, &name, 40, false).await;
    let id = &command.receipt.envelope.command_id;
    with_legacy_command_rows(&store, id, publish_terminal(&store, &agent, &command)).await;
    let worker = AgentCommandWorker::new(store.clone(), execution, "retry-trace".into()).unwrap();
    fault.insert("appName", app);
    let admin = client.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": times}, "data": fault,
        })
        .await
        .unwrap();
    let log = SettlementLog::default();
    // The thread-local subscriber also covers the scheduler's spawned tasks
    // because the tests that call this helper use a current-thread runtime.
    let subscriber = log.subscriber();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let (stop, shutdown) = watch::channel(false);
    let scheduler = crate::commands::CommandScheduler::new(worker)
        .with_reconcile_pacing(true)
        .spawn(shutdown);
    let observed = tokio::time::timeout(Duration::from_secs(15), async {
        while log.reconciliation_events().len() < 2 {
            log.written.notified().await;
        }
    })
    .await;
    stop.send(true).unwrap();
    scheduler.await.unwrap();
    admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    let durable = store.get_command(id).await.unwrap().unwrap();
    client.database(&name).drop().await.unwrap();

    let events = log.reconciliation_events();
    assert!(observed.is_ok(), "trace did not complete: {events:?}");
    assert_eq!(events.len(), 2, "{events:?}");
    for event in &events {
        assert_eq!(event["command_id"], id.as_str());
    }
    assert_eq!(durable.status, AgentResponseStatus::Completed);
    assert_eq!(durable.revision, command.revision + 1);
    assert_eq!(durable.work.dispatch, command.work.dispatch);
    events
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires failCommand on a disposable MongoDB replica set"]
async fn exhausted_transaction_attempts_warn_then_settle() {
    // A single abort retries inside the store. Exhaust the transaction budget
    // once so the scheduler owns the next attempt and logs the warning.
    let events = run_dispatched_with_fault(
        i32::try_from(TRANSACTION_ATTEMPTS).unwrap(),
        doc! {
            "failCommands": ["update"],
            "errorCode": 112_i32,
            "errorLabels": ["TransientTransactionError"],
        },
    )
    .await;
    assert_eq!(events[0]["message"], RETRY_MESSAGE);
    assert_eq!(events[0]["code"], CommandLedgerError::Conflict.code());
    assert_eq!(events[0]["transaction_attempt"], TRANSACTION_ATTEMPTS);
    assert_settlement(&events[1], 1, "commit_acknowledged", "committed");
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires failCommand on a disposable MongoDB replica set"]
async fn lost_commit_acknowledgement_logs_durable_settlement() {
    let events = run_dispatched_with_fault(
        5,
        doc! {
            "failCommands": ["commitTransaction"],
            "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired", "errmsg": "test"},
        },
    )
    .await;
    assert_settlement(&events[0], 1, "majority_readback", "commit_unknown");
    assert_eq!(events[1]["message"], RETRY_MESSAGE);
    assert_eq!(events[1]["code"], CommandLedgerError::Unavailable.code());
    assert_eq!(events[1]["transaction_attempt"], 1);
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn only_terminal_readback_logs_and_peer_settlement_keeps_unknown_attribution() {
    let (client, name) = database("reconcile_peer_readback").await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    let id = &command.receipt.envelope.command_id;
    with_legacy_command_rows(&store, id, publish_terminal(&store, &agent, &command)).await;
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let expected = reconcile::apply(&store, id, &mut session).await.unwrap();
    assert_eq!(expected.status, AgentResponseStatus::Completed);
    let operation_time = session.operation_time();
    session.abort_guarded().await.unwrap();

    let log = SettlementLog::default();
    reconcile_readback::observe(&store, &expected, 3, operation_time)
        .with_subscriber(log.subscriber())
        .await;
    let mut missing = expected.clone();
    missing.receipt.envelope.command_id = AgentCommandId::generate();
    reconcile_readback::observe(&store, &missing, 3, operation_time)
        .with_subscriber(log.subscriber())
        .await;
    assert!(log.settlements().is_empty());

    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let durable = peer.reconcile_command(id).await.unwrap();
    assert_eq!(durable.status, AgentResponseStatus::Completed);
    assert_eq!(durable.work.dispatch, command.work.dispatch);
    reconcile_readback::observe(&store, &expected, 3, operation_time)
        .with_subscriber(log.subscriber())
        .await;
    log.assert_readback(id, 3);
    client.database(&name).drop().await.unwrap();
}
